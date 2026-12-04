// SPDX-License-Identifier: MIT

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
};

use rustls::{
    ServerConfig, ServerConnection,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};

use super::*;

const CERTIFICATE: &[u8] = include_bytes!("tests/localhost.cert.der");
const PRIVATE_KEY: &[u8] = include_bytes!("tests/localhost.key.der");

struct Server {
    url: String,
    started: mpsc::Receiver<()>,
    stop: mpsc::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            t.join().expect("ok");
        }
    }
}

fn serve(
    handler: impl FnOnce(TcpStream, mpsc::Sender<()>, mpsc::Receiver<()>) + Send + 'static,
) -> Server {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("ok");
    listener.set_nonblocking(true).expect("ok");
    let port = listener.local_addr().expect("ok").port();
    let (started, ready) = mpsc::channel();
    let (stop, stopped) = mpsc::channel();
    let thread = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));
                    handler(stream, started, stopped);
                    return;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline
                        || stopped.recv_timeout(Duration::from_millis(10)).is_ok()
                    {
                        return;
                    }
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    Server {
        url: format!("https://localhost:{port}/update"),
        started: ready,
        stop,
        thread: Some(thread),
    }
}

fn trickle(
    mut stream: TcpStream,
    bytes: &[u8],
    started: mpsc::Sender<()>,
    stopped: mpsc::Receiver<()>,
) {
    if stream.write_all(&bytes[..1]).is_err() {
        return;
    }
    let _ = started.send(());
    for &b in bytes[1..].iter().take(120) {
        if stopped.recv_timeout(Duration::from_millis(50)).is_ok()
            || stream.write_all(&[b]).is_err()
        {
            return;
        }
    }
}

fn tls_response(
    mut stream: TcpStream,
    started: mpsc::Sender<()>,
    stopped: mpsc::Receiver<()>,
    fragmented: bool,
) {
    let cfg =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("ok")
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(CERTIFICATE)],
                PrivatePkcs8KeyDer::from(PRIVATE_KEY).into(),
            )
            .expect("ok");
    let mut conn = ServerConnection::new(Arc::new(cfg)).expect("ok");
    let (mut req, mut b) = (Vec::new(), [0]);
    {
        let mut tls = rustls::Stream::new(&mut conn, &mut stream);
        while !req.ends_with(b"\r\n\r\n") {
            if tls.read_exact(&mut b).is_err() {
                return;
            }
            req.push(b[0]);
        }
        tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nConnection: close\r\n\r\n")
            .expect("ok");
        tls.flush().expect("ok");
    }
    conn.writer().write_all(&[b'x'; 4096]).expect("ok");
    let mut enc = Vec::new();
    while conn.wants_write() {
        conn.write_tls(&mut enc).expect("ok");
    }
    if fragmented {
        trickle(stream, &enc, started, stopped);
    } else {
        stream.write_all(&enc).expect("ok");
    }
}

fn client(
    cancel: &InstallCancel,
    idle_ms: u64,
    conn_ms: u64,
    trust: bool,
    proxy: Option<ureq::Proxy>,
) -> ureq::Agent {
    let mut cfg = ureq::Agent::config_builder()
        .proxy(proxy)
        .timeout_connect(Some(Duration::from_millis(conn_ms)))
        .timeout_recv_response(Some(Duration::from_secs(4)));
    if trust {
        cfg = cfg.tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs([ureq::tls::Certificate::from_der(CERTIFICATE)].into())
                .build(),
        );
    }
    agent_with_config(cfg.build(), Duration::from_millis(idle_ms), cancel)
}

#[test]
fn https_direct_proxy_untrusted_cancel_and_timeouts() {
    for proxied in [false, true] {
        let srv = serve(move |mut stream, started, stopped| {
            if proxied {
                let (mut req, mut b) = (Vec::new(), [0]);
                while !req.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut b).expect("ok");
                    req.push(b[0]);
                }
                assert!(req.starts_with(b"CONNECT localhost:443 HTTP/1.1\r\n"));
                stream
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .expect("ok");
            }
            tls_response(stream, started, stopped, false);
        });
        let proxy = proxied.then(|| {
            ureq::Proxy::new(
                srv.url
                    .replace("https://localhost", "http://127.0.0.1")
                    .trim_end_matches("/update"),
            )
            .expect("ok")
        });
        let url = if proxied {
            "https://localhost:443/update"
        } else {
            &srv.url
        };
        let mut body = Vec::new();
        client(&InstallCancel::new(), 4000, 4000, true, proxy)
            .get(url)
            .call()
            .expect("ok")
            .body_mut()
            .as_reader()
            .read_to_end(&mut body)
            .expect("ok");
        assert_eq!(body, vec![b'x'; 4096]);
    }

    let srv = serve(|s, st, sp| tls_response(s, st, sp, true));
    let err = client(&InstallCancel::new(), 2000, 2000, false, None)
        .get(&srv.url)
        .call()
        .expect_err("err");
    assert!(err.to_string().contains("invalid peer certificate"));

    let srv = serve(|s, st, sp| tls_response(s, st, sp, true));
    let cancel = InstallCancel::new();
    let mut resp = client(&cancel, 10_000, 4000, true, None)
        .get(&srv.url)
        .call()
        .expect("ok");
    srv.started
        .recv_timeout(Duration::from_secs(4))
        .expect("ok");
    let c2 = cancel.clone();
    thread::scope(|scope| {
        let tc = scope.spawn(|| {
            thread::sleep(Duration::from_millis(150));
            c2.cancel();
            Instant::now()
        });
        assert!(
            resp.body_mut()
                .as_reader()
                .read_to_end(&mut Vec::new())
                .is_err()
        );
        assert!(
            Instant::now().saturating_duration_since(tc.join().expect("ok"))
                < Duration::from_secs(3)
        );
    });

    let srv = serve(|s, st, sp| tls_response(s, st, sp, true));
    let mut resp = client(&InstallCancel::new(), 400, 4000, true, None)
        .get(&srv.url)
        .call()
        .expect("ok");
    let t0 = Instant::now();
    let err = resp
        .body_mut()
        .as_reader()
        .read_to_end(&mut Vec::new())
        .expect_err("err");
    assert!(describe_read_error(&err).contains("stalled") && t0.elapsed() < Duration::from_secs(3));

    let srv = serve(|s, st, sp| {
        let mut r = vec![0x16, 0x03, 0x03, 0x10, 0x00];
        r.extend([0; 4096]);
        trickle(s, &r, st, sp);
    });
    let t0 = Instant::now();
    let err = client(&InstallCancel::new(), 10_000, 400, true, None)
        .get(&srv.url)
        .call()
        .expect_err("err");
    assert!(
        matches!(err, ureq::Error::Timeout(ureq::Timeout::Connect))
            && t0.elapsed() < Duration::from_secs(3)
    );
}
