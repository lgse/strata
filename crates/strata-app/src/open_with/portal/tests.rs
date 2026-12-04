// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ffi::CString,
    io::{BufRead, BufReader},
    os::unix::{ffi::OsStrExt, io::AsRawFd},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use gio::prelude::*;
use glib::variant::{Handle, ObjectPath, ToVariant};
use strata_test_support::PrivateContext;

use super::{
    OPEN_URI_IFACE, PORTAL_BUS, PORTAL_PATH, PortalOutcome, REQUEST_IFACE, open_on_connection,
};

const REQUEST_PREFIX: &str = "/org/freedesktop/portal/desktop/request";
const XML: &str = r#"<node><interface name="org.freedesktop.portal.OpenURI">
<method name="OpenURI"><arg type="s" name="p" direction="in"/><arg type="s" name="u" direction="in"/><arg type="a{sv}" name="o" direction="in"/><arg type="o" name="h" direction="out"/></method>
<method name="OpenFile"><arg type="s" name="p" direction="in"/><arg type="h" name="f" direction="in"/><arg type="a{sv}" name="o" direction="in"/><arg type="o" name="h" direction="out"/></method>
</interface></node>"#;

pub(in crate::open_with) struct PrivateBus {
    _dir: tempfile::TempDir,
    child: Child,
    address: String,
}

impl PrivateBus {
    pub(in crate::open_with) fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (cfg, sock) = (dir.path().join("bus.conf"), dir.path().join("bus"));
        std::fs::write(&cfg, format!(
            "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\
             <busconfig><type>session</type><listen>unix:path={}</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
            sock.display()
        )).unwrap();
        let mut child = Command::new("dbus-daemon")
            .args(["--nofork", "--print-address=1"])
            .arg(format!("--config-file={}", cfg.display()))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_owned();
        assert!(!address.is_empty());
        Self {
            _dir: dir,
            child,
            address,
        }
    }
    pub(in crate::open_with) fn address(&self) -> &str {
        &self.address
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Debug)]
pub(in crate::open_with) struct PortalCall {
    pub(in crate::open_with) method: String,
    pub(in crate::open_with) parent_window: String,
    pub(in crate::open_with) ask: Option<bool>,
    pub(in crate::open_with) handle_token: Option<String>,
    pub(in crate::open_with) uri: Option<String>,
    pub(in crate::open_with) fd_path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub(in crate::open_with) enum MockReply {
    EmitAfterReturn {
        code: u32,
        custom_path: Option<String>,
    },
    EmitBeforeReturn {
        code: u32,
        custom_path: Option<String>,
    },
    EmitAfterUnrelatedResponses {
        code: u32,
        custom_path: Option<String>,
    },
    DbusError(&'static str, &'static str),
    Hang,
}

impl MockReply {
    pub(in crate::open_with) fn ok() -> Self {
        Self::EmitAfterReturn {
            code: 0,
            custom_path: None,
        }
    }
    pub(in crate::open_with) fn cancelled() -> Self {
        Self::EmitAfterReturn {
            code: 1,
            custom_path: None,
        }
    }
    pub(in crate::open_with) fn failed() -> Self {
        Self::EmitAfterReturn {
            code: 2,
            custom_path: None,
        }
    }
}

#[derive(Clone)]
struct MockState {
    calls: Rc<RefCell<Vec<PortalCall>>>,
    replies: Rc<RefCell<VecDeque<MockReply>>>,
}

impl MockState {
    fn handle(
        &self,
        conn: gio::DBusConnection,
        sender: &str,
        method: &str,
        params: &glib::Variant,
        inv: gio::DBusMethodInvocation,
    ) {
        let rec = decode_call(method, params, &inv);
        let tok = rec.handle_token.clone().unwrap_or_else(|| "missing".into());
        self.calls.borrow_mut().push(rec);
        let reply = self
            .replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(MockReply::ok);
        let pred = format!(
            "{REQUEST_PREFIX}/{}/{tok}",
            sender.trim_start_matches(':').replace('.', "_")
        );
        let ret = |i: gio::DBusMethodInvocation, p: &str| {
            i.return_value(Some(&(ObjectPath::try_from(p).unwrap(),).to_variant()))
        };
        match reply {
            MockReply::DbusError(n, m) => inv.return_dbus_error(n, m),
            MockReply::Hang => ret(inv, &pred),
            MockReply::EmitBeforeReturn { code, custom_path } => {
                let p = custom_path.unwrap_or(pred);
                emit_resp(&conn, sender, &p, code);
                ret(inv, &p);
            }
            MockReply::EmitAfterReturn { code, custom_path } => {
                let (p, d) = (custom_path.unwrap_or(pred), sender.to_owned());
                ret(inv, &p);
                glib::MainContext::ref_thread_default()
                    .invoke_local(move || emit_resp(&conn, &d, &p, code));
            }
            MockReply::EmitAfterUnrelatedResponses { code, custom_path } => {
                let (p, d, other) = (
                    custom_path.unwrap_or(pred),
                    sender.to_owned(),
                    format!("{REQUEST_PREFIX}/other/99"),
                );
                emit_resp(&conn, sender, &other, 1);
                ret(inv, &p);
                glib::MainContext::ref_thread_default().invoke_local(move || {
                    emit_resp(&conn, &d, &other, 2);
                    emit_resp(&conn, &d, &p, code);
                });
            }
        }
    }
}

pub(in crate::open_with) struct MockPortal {
    connection: gio::DBusConnection,
    registration: Option<gio::RegistrationId>,
    state: MockState,
}

impl MockPortal {
    pub(in crate::open_with) fn start_on(address: &str) -> Self {
        let connection = connect_bus(address);
        let state = MockState {
            calls: Rc::new(RefCell::new(Vec::new())),
            replies: Rc::new(RefCell::new(VecDeque::new())),
        };
        let iface = gio::DBusNodeInfo::for_xml(XML)
            .unwrap()
            .lookup_interface(OPEN_URI_IFACE)
            .unwrap();
        let h = state.clone();
        let reg = connection
            .register_object(PORTAL_PATH, &iface)
            .method_call(move |c, s, _, _, m, p, i| h.handle(c, s.unwrap(), m, &p, i))
            .build()
            .unwrap();
        let rep = connection
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&(PORTAL_BUS, 0_u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                5_000,
                gio::Cancellable::NONE,
            )
            .unwrap();
        assert_eq!(rep.get::<(u32,)>(), Some((1,)));
        Self {
            connection,
            registration: Some(reg),
            state,
        }
    }
    pub(in crate::open_with) fn queue_reply(&self, r: MockReply) {
        self.state.replies.borrow_mut().push_back(r);
    }
    pub(in crate::open_with) fn calls(&self) -> Vec<PortalCall> {
        self.state.calls.borrow().clone()
    }
    pub(in crate::open_with) fn clear_calls(&self) {
        self.state.calls.borrow_mut().clear();
    }
}

impl Drop for MockPortal {
    fn drop(&mut self) {
        if let Some(r) = self.registration.take() {
            let _ = self.connection.unregister_object(r);
        }
        let _ = self.connection.close_sync(gio::Cancellable::NONE);
    }
}

fn connect_bus(address: &str) -> gio::DBusConnection {
    gio::DBusConnection::for_address_sync(
        address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        gio::Cancellable::NONE,
    )
    .unwrap()
}

fn decode_call(
    method: &str,
    params: &glib::Variant,
    inv: &gio::DBusMethodInvocation,
) -> PortalCall {
    let opts = |o: &HashMap<String, glib::Variant>| {
        (
            o.get("ask").and_then(glib::Variant::get::<bool>),
            o.get("handle_token").and_then(glib::Variant::get::<String>),
        )
    };
    match method {
        "OpenFile" => {
            let (parent_window, Handle(idx), o) = params
                .get::<(String, Handle, HashMap<String, glib::Variant>)>()
                .unwrap();
            let fd = inv.message().unix_fd_list().unwrap().get(idx).unwrap();
            let fd_path = std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd())).unwrap();
            let (ask, handle_token) = opts(&o);
            PortalCall {
                method: method.into(),
                parent_window,
                ask,
                handle_token,
                uri: None,
                fd_path: Some(fd_path),
            }
        }
        "OpenURI" => {
            let (parent_window, uri, o) = params
                .get::<(String, String, HashMap<String, glib::Variant>)>()
                .unwrap();
            assert!(inv.message().unix_fd_list().is_none());
            let (ask, handle_token) = opts(&o);
            PortalCall {
                method: method.into(),
                parent_window,
                ask,
                handle_token,
                uri: Some(uri),
                fd_path: None,
            }
        }
        other => panic!("unexpected {other}"),
    }
}

fn emit_resp(conn: &gio::DBusConnection, dest: &str, path: &str, code: u32) {
    let empty: HashMap<&str, glib::Variant> = HashMap::new();
    conn.emit_signal(
        Some(dest),
        path,
        REQUEST_IFACE,
        "Response",
        Some(&(code, empty).to_variant()),
    )
    .unwrap();
}

#[expect(
    unsafe_code,
    reason = "create FIFO fixture to test O_NONBLOCK portal opening"
)]
fn create_fifo(path: &Path) {
    let c = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c` is a valid NUL-terminated path created by `CString`.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

#[test]
fn open_file_uri_fifo_signal_races_errors_and_zero_leak_cleanup() {
    let (ctx, bus, dir) = (
        PrivateContext::new(),
        PrivateBus::start(),
        tempfile::tempdir().unwrap(),
    );
    let (lf, ld, fifo) = (
        dir.path().join("notes.txt"),
        dir.path().join("folder"),
        dir.path().join("pipe"),
    );
    std::fs::write(&lf, "hello").unwrap();
    std::fs::create_dir(&ld).unwrap();
    create_fifo(&fifo);
    let (cf, cd, cp) = (
        std::fs::canonicalize(&lf).unwrap(),
        std::fs::canonicalize(&ld).unwrap(),
        std::fs::canonicalize(&fifo).unwrap(),
    );

    ctx.block_on(async {
        let (portal, client) = (MockPortal::start_on(bus.address()), connect_bus(bus.address()));
        let weak = client.downgrade();
        let (file, subdir, fifo_f) = (gio::File::for_path(&lf), gio::File::for_path(&ld), gio::File::for_path(&fifo));
        let (https, sftp) = (gio::File::for_uri("https://example.com/r.pdf"), gio::File::for_uri("sftp://files.example/d.txt"));

        for (t, ask) in [(&file, true), (&subdir, false), (&https, true), (&sftp, false)] {
            assert_eq!(open_on_connection(&client, t, ask).await, PortalOutcome::Opened);
        }
        assert_eq!(glib::future_with_timeout(Duration::from_secs(2), open_on_connection(&client, &fifo_f, true)).await, Ok(PortalOutcome::Opened));

        let calls = portal.calls();
        for (c, m, ask, fd, uri) in [
            (&calls[0], "OpenFile", true, Some(cf.as_path()), None),
            (&calls[1], "OpenFile", false, Some(cd.as_path()), None),
            (&calls[2], "OpenURI", true, None, Some("https://example.com/r.pdf")),
            (&calls[3], "OpenURI", false, None, Some("sftp://files.example/d.txt")),
            (&calls[4], "OpenFile", true, Some(cp.as_path()), None),
        ] {
            assert!((c.method.as_str(), c.parent_window.as_str(), c.ask, c.handle_token.is_some()) == (m, "", Some(ask), true) && (c.fd_path.as_deref(), c.uri.as_deref()) == (fd, uri));
        }

        for r in [
            MockReply::EmitBeforeReturn { code: 0, custom_path: None },
            MockReply::EmitBeforeReturn { code: 0, custom_path: Some(format!("{REQUEST_PREFIX}/legacy/41")) },
            MockReply::EmitAfterReturn { code: 0, custom_path: Some(format!("{REQUEST_PREFIX}/legacy/42")) },
            MockReply::EmitAfterUnrelatedResponses { code: 0, custom_path: Some(format!("{REQUEST_PREFIX}/legacy/43")) },
        ] {
            portal.queue_reply(r);
            assert_eq!(open_on_connection(&client, &file, true).await, PortalOutcome::Opened);
        }

        portal.queue_reply(MockReply::cancelled());
        assert_eq!(open_on_connection(&client, &file, true).await, PortalOutcome::Cancelled);
        portal.queue_reply(MockReply::failed());
        assert!(matches!(open_on_connection(&client, &file, true).await, PortalOutcome::Failed(_)));
        portal.queue_reply(MockReply::DbusError("org.freedesktop.portal.Error.NotAllowed", "rejected"));
        assert!(matches!(open_on_connection(&client, &file, true).await, PortalOutcome::Failed(m) if m.contains("rejected")));

        let before = portal.calls().len();
        assert!(matches!(open_on_connection(&client, &gio::File::for_path(dir.path().join("missing")), true).await, PortalOutcome::Failed(_)) && portal.calls().len() == before);

        portal.queue_reply(MockReply::Hang);
        let (c2, f2) = (client.clone(), file.clone());
        let h = glib::MainContext::ref_thread_default().spawn_local(async move { open_on_connection(&c2, &f2, true).await });
        let dl = Instant::now() + Duration::from_secs(2);
        while portal.calls().len() <= before && Instant::now() < dl { glib::timeout_future(Duration::from_millis(5)).await; }
        assert_eq!(portal.calls().len(), before + 1);
        h.abort();
        drop(h);
        glib::timeout_future(Duration::from_millis(20)).await;

        let _ = client.close_future().await;
        drop(client);
        let dl = Instant::now() + Duration::from_secs(2);
        while weak.upgrade().is_some() && Instant::now() < dl { glib::timeout_future(Duration::from_millis(5)).await; }
        assert!(weak.upgrade().is_none(), "signal subscriptions must not leak DBusConnection");
    });
}
