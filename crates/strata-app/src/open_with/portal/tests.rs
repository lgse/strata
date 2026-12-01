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

const MOCK_OPEN_URI_XML: &str = r#"
<node>
  <interface name="org.freedesktop.portal.OpenURI">
    <method name="OpenURI">
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="s" name="uri" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="o" name="handle" direction="out"/>
    </method>
    <method name="OpenFile">
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="h" name="fd" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="o" name="handle" direction="out"/>
    </method>
  </interface>
</node>
"#;

pub(in crate::open_with) struct PrivateBus {
    _dir: tempfile::TempDir,
    child: Child,
    address: String,
}

impl PrivateBus {
    pub(in crate::open_with) fn start() -> Self {
        let dir = tempfile::tempdir().expect("private dbus dir");
        let config = dir.path().join("bus.conf");
        let socket = dir.path().join("bus");
        std::fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
                socket.display()
            ),
        )
        .expect("write private bus config");

        let mut child = Command::new("dbus-daemon")
            .args(["--nofork", "--print-address=1"])
            .arg(format!("--config-file={}", config.display()))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn private dbus-daemon");

        let stdout = child.stdout.take().expect("dbus-daemon stdout");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read dbus-daemon address");
        let address = line.trim().to_owned();
        assert!(
            !address.is_empty(),
            "private dbus-daemon printed an address"
        );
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

struct IncomingCall<'a> {
    connection: gio::DBusConnection,
    sender: &'a str,
    method: &'a str,
    params: &'a glib::Variant,
    invocation: gio::DBusMethodInvocation,
}

struct MockState {
    calls: Rc<RefCell<Vec<PortalCall>>>,
    replies: Rc<RefCell<VecDeque<MockReply>>>,
}

impl MockState {
    fn handle(&self, call: IncomingCall<'_>) {
        let recorded = decode_call(call.method, call.params, &call.invocation);
        let token = recorded
            .handle_token
            .clone()
            .unwrap_or_else(|| "missing".to_owned());
        self.calls.borrow_mut().push(recorded);

        let reply = self
            .replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(MockReply::ok);
        let sender_segment = call.sender.trim_start_matches(':').replace('.', "_");
        let predicted = format!("{REQUEST_PREFIX}/{sender_segment}/{token}");

        match reply {
            MockReply::DbusError(name, message) => {
                call.invocation.return_dbus_error(name, message);
            }
            MockReply::Hang => {
                return_handle(call.invocation, &predicted);
            }
            MockReply::EmitBeforeReturn { code, custom_path } => {
                let path = custom_path.unwrap_or(predicted);
                emit_response(&call.connection, call.sender, &path, code);
                return_handle(call.invocation, &path);
            }
            MockReply::EmitAfterReturn { code, custom_path } => {
                let path = custom_path.unwrap_or(predicted);
                return_handle(call.invocation, &path);
                let sender = call.sender.to_owned();
                let connection = call.connection;
                glib::MainContext::ref_thread_default().invoke_local(move || {
                    emit_response(&connection, &sender, &path, code);
                });
            }
            MockReply::EmitAfterUnrelatedResponses { code, custom_path } => {
                let path = custom_path.unwrap_or(predicted);
                let unrelated = format!("{REQUEST_PREFIX}/other/99");
                emit_response(&call.connection, call.sender, &unrelated, 1);
                return_handle(call.invocation, &path);
                let sender = call.sender.to_owned();
                let connection = call.connection;
                glib::MainContext::ref_thread_default().invoke_local(move || {
                    emit_response(&connection, &sender, &unrelated, 2);
                    emit_response(&connection, &sender, &path, code);
                });
            }
        }
    }
}

fn return_handle(invocation: gio::DBusMethodInvocation, path: &str) {
    let handle = ObjectPath::try_from(path).expect("valid request path");
    invocation.return_value(Some(&(handle,).to_variant()));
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

        let info = gio::DBusNodeInfo::for_xml(MOCK_OPEN_URI_XML).expect("valid mock portal XML");
        let iface = info
            .lookup_interface(OPEN_URI_IFACE)
            .expect("OpenURI interface");
        let handler_state = MockState {
            calls: Rc::clone(&state.calls),
            replies: Rc::clone(&state.replies),
        };

        let registration = connection
            .register_object(PORTAL_PATH, &iface)
            .method_call(
                move |connection, sender, _, _, method, params, invocation| {
                    handler_state.handle(IncomingCall {
                        connection,
                        sender: sender.expect("message bus sender"),
                        method,
                        params: &params,
                        invocation,
                    });
                },
            )
            .build()
            .expect("register mock OpenURI portal");

        claim_portal_name(&connection);
        Self {
            connection,
            registration: Some(registration),
            state,
        }
    }

    pub(in crate::open_with) fn queue_reply(&self, reply: MockReply) {
        self.state.replies.borrow_mut().push_back(reply);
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
        if let Some(reg) = self.registration.take() {
            let _ = self.connection.unregister_object(reg);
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
    .expect("connect to private dbus-daemon")
}

fn claim_portal_name(connection: &gio::DBusConnection) {
    let reply = connection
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
        .expect("RequestName for mock portal");
    assert_eq!(reply.get::<(u32,)>(), Some((1,)));
}

fn decode_call(
    method: &str,
    params: &glib::Variant,
    invocation: &gio::DBusMethodInvocation,
) -> PortalCall {
    match method {
        "OpenFile" => {
            let (parent_window, Handle(fd_index), options) = params
                .get::<(String, Handle, HashMap<String, glib::Variant>)>()
                .expect("OpenFile parameters");
            let fd_list = invocation
                .message()
                .unix_fd_list()
                .expect("OpenFile carries UnixFDList");
            let owned_fd = fd_list.get(fd_index).expect("valid fd index");
            let fd_path = std::fs::read_link(format!("/proc/self/fd/{}", owned_fd.as_raw_fd()))
                .expect("resolve received fd path");
            PortalCall {
                method: method.to_owned(),
                parent_window,
                ask: options.get("ask").and_then(glib::Variant::get::<bool>),
                handle_token: options
                    .get("handle_token")
                    .and_then(glib::Variant::get::<String>),
                uri: None,
                fd_path: Some(fd_path),
            }
        }
        "OpenURI" => {
            let (parent_window, uri, options) = params
                .get::<(String, String, HashMap<String, glib::Variant>)>()
                .expect("OpenURI parameters");
            assert!(
                invocation.message().unix_fd_list().is_none(),
                "OpenURI must not attach a UnixFDList"
            );
            PortalCall {
                method: method.to_owned(),
                parent_window,
                ask: options.get("ask").and_then(glib::Variant::get::<bool>),
                handle_token: options
                    .get("handle_token")
                    .and_then(glib::Variant::get::<String>),
                uri: Some(uri),
                fd_path: None,
            }
        }
        other => panic!("unexpected OpenURI portal method {other}"),
    }
}

fn emit_response(connection: &gio::DBusConnection, destination: &str, path: &str, code: u32) {
    let empty: HashMap<&str, glib::Variant> = HashMap::new();
    let payload = (code, empty).to_variant();
    connection
        .emit_signal(
            Some(destination),
            path,
            REQUEST_IFACE,
            "Response",
            Some(&payload),
        )
        .expect("emit portal Request::Response");
}

#[expect(
    unsafe_code,
    reason = "create a FIFO fixture to test O_NONBLOCK portal opening"
)]
fn create_fifo(path: &Path) {
    let c_path = CString::new(path.as_os_str().as_bytes()).expect("valid FIFO path");
    // SAFETY: `c_path` is a valid NUL-terminated path created by `CString`.
    let status = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(status, 0, "mkfifo failed for {}", path.display());
}

fn assert_open_file(call: &PortalCall, expected_ask: bool, expected_path: &Path) {
    assert_eq!(call.method, "OpenFile");
    assert_eq!(call.parent_window, "");
    assert_eq!(call.ask, Some(expected_ask));
    assert!(call.handle_token.is_some());
    assert_eq!(call.fd_path.as_deref(), Some(expected_path));
}

fn assert_open_uri(call: &PortalCall, expected_ask: bool, expected_uri: &str) {
    assert_eq!(call.method, "OpenURI");
    assert_eq!(call.parent_window, "");
    assert_eq!(call.ask, Some(expected_ask));
    assert!(call.handle_token.is_some());
    assert_eq!(call.uri.as_deref(), Some(expected_uri));
}

async fn abort_hanging_call(portal: &MockPortal, client: &gio::DBusConnection, file: &gio::File) {
    let before = portal.calls().len();
    portal.queue_reply(MockReply::Hang);
    let client_for_cancel = client.clone();
    let file_for_cancel = file.clone();
    let handle = glib::MainContext::ref_thread_default().spawn_local(async move {
        open_on_connection(&client_for_cancel, &file_for_cancel, true).await
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while portal.calls().len() <= before && Instant::now() < deadline {
        glib::timeout_future(Duration::from_millis(5)).await;
    }
    assert_eq!(portal.calls().len(), before + 1);
    handle.abort();
    drop(handle);
    glib::timeout_future(Duration::from_millis(20)).await;
}

#[test]
fn open_file_and_open_uri_send_expected_methods_fds_and_ask_flag() {
    let ctx = PrivateContext::new();
    let bus = PrivateBus::start();
    let dir = tempfile::tempdir().expect("local fixture dir");
    let local_file = dir.path().join("notes.txt");
    let local_subdir = dir.path().join("folder");
    std::fs::write(&local_file, "hello").expect("write notes.txt");
    std::fs::create_dir(&local_subdir).expect("create folder");
    let canonical_file = std::fs::canonicalize(&local_file).expect("canonical file");
    let canonical_dir = std::fs::canonicalize(&local_subdir).expect("canonical dir");

    ctx.block_on(async {
        let portal = MockPortal::start_on(bus.address());
        let client = connect_bus(bus.address());
        let file = gio::File::for_path(&local_file);
        let subdir = gio::File::for_path(&local_subdir);
        let https = gio::File::for_uri("https://example.com/report.pdf");
        let sftp = gio::File::for_uri("sftp://files.example/doc.txt");

        for (target, ask) in [
            (&file, true),
            (&file, false),
            (&subdir, true),
            (&https, true),
            (&sftp, false),
        ] {
            assert_eq!(
                open_on_connection(&client, target, ask).await,
                PortalOutcome::Opened
            );
        }

        let calls = portal.calls();
        assert_eq!(calls.len(), 5);
        assert_open_file(&calls[0], true, &canonical_file);
        assert_open_file(&calls[1], false, &canonical_file);
        assert_open_file(&calls[2], true, &canonical_dir);
        assert_open_uri(&calls[3], true, "https://example.com/report.pdf");
        assert_open_uri(&calls[4], false, "sftp://files.example/doc.txt");

        let _ = client.close_future().await;
    });
}

#[test]
fn open_file_on_fifo_uses_nonblocking_open_without_hanging() {
    let ctx = PrivateContext::new();
    let bus = PrivateBus::start();
    let dir = tempfile::tempdir().expect("fifo fixture dir");
    let fifo = dir.path().join("named.pipe");
    create_fifo(&fifo);
    let canonical_fifo = std::fs::canonicalize(&fifo).expect("canonical fifo");

    ctx.block_on(async {
        let portal = MockPortal::start_on(bus.address());
        let client = connect_bus(bus.address());
        let target = gio::File::for_path(&fifo);

        let outcome = glib::future_with_timeout(
            Duration::from_secs(2),
            open_on_connection(&client, &target, true),
        )
        .await
        .expect("FIFO open must not block waiting for a writer");
        assert_eq!(outcome, PortalOutcome::Opened);

        let calls = portal.calls();
        assert_eq!(calls.len(), 1);
        assert_open_file(&calls[0], true, &canonical_fifo);

        let _ = client.close_future().await;
    });
}

#[test]
fn response_race_before_return_and_custom_request_path_both_resolve() {
    let ctx = PrivateContext::new();
    let bus = PrivateBus::start();
    let dir = tempfile::tempdir().expect("local fixture dir");
    let local_file = dir.path().join("race.txt");
    std::fs::write(&local_file, "race").expect("write race.txt");
    let file = gio::File::for_path(&local_file);

    ctx.block_on(async {
        let portal = MockPortal::start_on(bus.address());
        let client = connect_bus(bus.address());

        // Response emitted BEFORE OpenFile returns must still be captured by the pre-call subscription.
        portal.queue_reply(MockReply::EmitBeforeReturn {
            code: 0,
            custom_path: None,
        });
        assert_eq!(
            open_on_connection(&client, &file, true).await,
            PortalOutcome::Opened
        );

        // Legacy portal emitting Response BEFORE returning a non-predicted handle path must resolve.
        portal.queue_reply(MockReply::EmitBeforeReturn {
            code: 0,
            custom_path: Some("/org/freedesktop/portal/desktop/request/legacy/41".to_owned()),
        });
        assert_eq!(
            open_on_connection(&client, &file, true).await,
            PortalOutcome::Opened
        );

        // Legacy portal emitting Response immediately AFTER returning a non-predicted path must resolve.
        portal.queue_reply(MockReply::EmitAfterReturn {
            code: 0,
            custom_path: Some("/org/freedesktop/portal/desktop/request/legacy/42".to_owned()),
        });
        assert_eq!(
            open_on_connection(&client, &file, true).await,
            PortalOutcome::Opened
        );

        // Unrelated Request::Response signals on other paths before and after return must be ignored.
        portal.queue_reply(MockReply::EmitAfterUnrelatedResponses {
            code: 0,
            custom_path: Some("/org/freedesktop/portal/desktop/request/legacy/43".to_owned()),
        });
        assert_eq!(
            open_on_connection(&client, &file, true).await,
            PortalOutcome::Opened
        );

        let _ = client.close_future().await;
    });
}

#[test]
fn portal_errors_and_subscription_cleanup_release_connection_without_leaks() {
    let ctx = PrivateContext::new();
    let bus = PrivateBus::start();
    let dir = tempfile::tempdir().expect("local fixture dir");
    let local_file = dir.path().join("doc.txt");
    std::fs::write(&local_file, "doc").expect("write doc.txt");
    let file = gio::File::for_path(&local_file);
    let missing = gio::File::for_path(dir.path().join("missing.txt"));

    ctx.block_on(async {
        let portal = MockPortal::start_on(bus.address());
        let client = connect_bus(bus.address());
        let weak = client.downgrade();

        portal.queue_reply(MockReply::cancelled());
        assert_eq!(
            open_on_connection(&client, &file, true).await,
            PortalOutcome::Cancelled
        );

        portal.queue_reply(MockReply::failed());
        assert!(matches!(
            open_on_connection(&client, &file, true).await,
            PortalOutcome::Failed(_)
        ));

        portal.queue_reply(MockReply::DbusError(
            "org.freedesktop.portal.Error.NotAllowed",
            "portal rejected request",
        ));
        assert!(matches!(
            open_on_connection(&client, &file, true).await,
            PortalOutcome::Failed(message) if message.contains("portal rejected request")
        ));

        let calls_before_missing = portal.calls().len();
        assert!(matches!(
            open_on_connection(&client, &missing, true).await,
            PortalOutcome::Failed(_)
        ));
        assert_eq!(portal.calls().len(), calls_before_missing);

        abort_hanging_call(&portal, &client, &file).await;
        let _ = client.close_future().await;
        drop(client);

        let deadline = Instant::now() + Duration::from_secs(2);
        while weak.upgrade().is_some() && Instant::now() < deadline {
            glib::timeout_future(Duration::from_millis(5)).await;
        }
        assert!(
            weak.upgrade().is_none(),
            "signal subscriptions must not keep DBusConnection alive after completion, error, or cancellation"
        );
    });
}
