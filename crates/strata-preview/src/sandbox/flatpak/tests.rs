// SPDX-License-Identifier: MIT

use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc,
};

use rustix::process::{Pid, kill_process_group};
use strata_test_support::PrivateContext;

use super::*;

const XML: &str = r#"<node><interface name="org.freedesktop.portal.Flatpak">
<method name="Spawn"><arg type="ay" direction="in"/><arg type="aay" direction="in"/><arg type="a{uh}" direction="in"/><arg type="a{ss}" direction="in"/><arg type="u" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/></method>
<method name="SpawnSignal"><arg type="u" direction="in"/><arg type="u" direction="in"/><arg type="b" direction="in"/></method>
<signal name="SpawnExited"><arg type="u"/><arg type="u"/></signal>
</interface></node>"#;

type SpawnArguments = (
    Vec<u8>,
    Vec<Vec<u8>>,
    HashMap<u32, Handle>,
    HashMap<String, String>,
    u32,
    HashMap<String, glib::Variant>,
);

struct Bus {
    _directory: tempfile::TempDir,
    daemon: Child,
    address: String,
}

impl Bus {
    fn start() -> Self {
        let directory = tempfile::tempdir().expect("bus directory");
        let config = directory.path().join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\
                 <busconfig><type>session</type><listen>unix:path={}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
                directory.path().join("bus").display()
            ),
        )
        .expect("bus configuration");
        let mut daemon = Command::new("dbus-daemon")
            .args(["--nofork", "--print-address=1"])
            .arg(format!("--config-file={}", config.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("address pipe"))
            .read_line(&mut address)
            .expect("bus address");
        Self {
            _directory: directory,
            daemon,
            address: address.trim().to_owned(),
        }
    }

    fn connect(&self) -> gio::DBusConnection {
        gio::DBusConnection::for_address_sync(
            &self.address,
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )
        .expect("bus connection")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// What the portal was asked to expose, by the paths its descriptors name.
#[derive(Debug, PartialEq)]
struct Exposed {
    flags: u32,
    sandbox_flags: u32,
    readable: Vec<PathBuf>,
    writable: Vec<PathBuf>,
}

/// Starts the requested command unsandboxed, with the descriptors and environment it was given.
fn serve_spawn(
    connection: &gio::DBusConnection,
    parameters: &glib::Variant,
    invocation: gio::DBusMethodInvocation,
    exit_first: bool,
) -> Exposed {
    let (_, arguments, streams, environment, flags, options) =
        parameters.get::<SpawnArguments>().expect("spawn arguments");
    let descriptors = invocation.message().unix_fd_list().expect("descriptors");
    let descriptor = |handle: &Handle| descriptors.get(handle.0).expect("descriptor");
    let paths = |option: &str| {
        options[option]
            .get::<Vec<Handle>>()
            .expect("handles")
            .iter()
            .map(|handle| {
                use std::os::fd::AsRawFd;
                let fd = descriptor(handle);
                let flags = rustix::fs::fcntl_getfl(&fd).expect("descriptor flags");
                assert!(flags.contains(rustix::fs::OFlags::PATH));
                std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd())).expect("path")
            })
            .collect()
    };
    let exposed = Exposed {
        flags,
        sandbox_flags: options["sandbox-flags"].get().expect("sandbox flags"),
        readable: paths("sandbox-expose-fd-ro"),
        writable: paths("sandbox-expose-fd"),
    };
    let text = |argument: &Vec<u8>| {
        OsStr::from_bytes(argument.strip_suffix(b"\0").expect("terminated")).to_owned()
    };
    let mut child = Command::new(text(&arguments[0]))
        .args(arguments[1..].iter().map(text))
        .env_clear()
        .envs(environment)
        .stdin(descriptor(&streams[&0]))
        .stdout(descriptor(&streams[&1]))
        .stderr(descriptor(&streams[&2]))
        .process_group(0)
        .spawn()
        .expect("child");
    let pid = child.id();
    let (connection, client) = (
        connection.clone(),
        invocation.sender().expect("sender").to_string(),
    );
    let mut report = move || {
        let status = child.wait().expect("status").into_raw().cast_unsigned();
        connection
            .emit_signal(
                Some(&client),
                PORTAL_PATH,
                PORTAL_INTERFACE,
                "SpawnExited",
                Some(&(pid, status).to_variant()),
            )
            .expect("exit signal");
    };
    if exit_first {
        report();
        invocation.return_value(Some(&(pid,).to_variant()));
    } else {
        invocation.return_value(Some(&(pid,).to_variant()));
        thread::spawn(report);
    }
    exposed
}

fn serve_signal(parameters: &glib::Variant, invocation: gio::DBusMethodInvocation) {
    let (pid, signal, to_process_group) = parameters.get::<(u32, u32, bool)>().expect("signal");
    assert!(to_process_group && signal == Signal::KILL.as_raw().cast_unsigned());
    let group = Pid::from_raw(pid.cast_signed()).expect("process group");
    match kill_process_group(group, Signal::KILL) {
        Ok(()) => invocation.return_value(None),
        Err(_) => invocation.return_dbus_error("org.example.Error", "No such pid"),
    }
}

/// Strata's side of a fake portal on `bus`, and what each spawn exposed.
fn portal(bus: &Bus, exit_first: bool) -> (Arc<Portal>, mpsc::Receiver<Exposed>) {
    let connection = bus.connect();
    let (exposed, received) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    thread::spawn(move || {
        let context = PrivateContext::new();
        context
            .with_thread_default(|| {
                let interface = gio::DBusNodeInfo::for_xml(XML)
                    .expect("interface")
                    .lookup_interface(PORTAL_INTERFACE)
                    .expect("portal interface");
                let _registration = connection
                    .register_object(PORTAL_PATH, &interface)
                    .method_call(move |connection, _, _, _, method, parameters, invocation| {
                        if method == "Spawn" {
                            let request =
                                serve_spawn(&connection, &parameters, invocation, exit_first);
                            let _ = exposed.send(request);
                        } else {
                            serve_signal(&parameters, invocation);
                        }
                    })
                    .build()
                    .expect("registration");
                connection
                    .call_sync(
                        Some("org.freedesktop.DBus"),
                        "/org/freedesktop/DBus",
                        "org.freedesktop.DBus",
                        "RequestName",
                        Some(&(PORTAL_BUS, 0_u32).to_variant()),
                        None,
                        gio::DBusCallFlags::NONE,
                        CALL_TIMEOUT_MSEC,
                        gio::Cancellable::NONE,
                    )
                    .expect("portal name");
                ready.send(()).expect("test");
                glib::MainLoop::new(Some(&glib::MainContext::ref_thread_default()), false).run();
            })
            .expect("context");
    });
    started.recv().expect("portal");
    let portal = Portal::connect(bus.connect()).expect("portal connection");
    (Arc::new(portal), received)
}

fn shell(script: &str) -> Request {
    Request {
        arguments: ["/bin/sh", "-c", script].map(OsString::from).to_vec(),
        capture_stdout: true,
        ..Request::default()
    }
}

fn finish(instance: &Instance) -> ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = instance.try_wait().expect("status") {
            return status;
        }
        assert!(Instant::now() < deadline, "the exit was not reported");
        instance.wait_step(Duration::from_millis(20));
    }
}

#[test]
fn a_command_gets_only_its_streams_environment_and_exposed_paths() {
    let directory = tempfile::tempdir().expect("directory");
    let root = directory.path().canonicalize().expect("root");
    let (input, output) = (root.join("in put.png"), root.join("output"));
    std::fs::write(&input, b"").expect("input");
    std::fs::create_dir(&output).expect("output");
    let mut stdin = tempfile::tempfile().expect("stdin");
    stdin.write_all(b"secret").expect("secret");
    std::io::Seek::rewind(&mut stdin).expect("rewind");

    // An exit reported before the call returns must not be lost.
    for exit_first in [false, true] {
        let bus = Bus::start();
        let (portal, exposed) = portal(&bus, exit_first);
        let mut instance = portal
            .spawn(Request {
                environment: vec![("GREETING", "hello".to_owned())],
                readable: vec![input.clone()],
                writable: vec![output.clone()],
                stdin: (!exit_first).then(|| stdin.try_clone().expect("stdin").into()),
                share_gpu: exit_first,
                ..shell("printf '%s %s %s' \"$GREETING\" \"$(cat)\" \"${HOME-unset}\"; exit 3")
            })
            .expect("spawn");
        let mut printed = String::new();
        std::fs::File::from(instance.stdout().expect("stdout"))
            .read_to_string(&mut printed)
            .expect("output");
        let read = if exit_first { "" } else { "secret" };
        assert_eq!(printed, format!("hello {read} unset"));
        assert_eq!(finish(&instance).code(), Some(3));
        assert_eq!(
            exposed.recv().expect("request"),
            Exposed {
                // Cleared environment, sandboxed, no network, and tied to Strata's connection.
                flags: 1 | 4 | 8 | 16,
                sandbox_flags: if exit_first { 4 } else { 0 },
                readable: vec![input.clone()],
                writable: vec![output.clone()],
            }
        );
        drop(instance);
        assert!(portal.exits.processes().is_empty());
    }
}

#[test]
fn killing_stops_a_command_that_ignores_other_signals_and_its_children() {
    let bus = Bus::start();
    let (portal, _exposed) = portal(&bus, false);
    let mut instance = portal
        .spawn(shell(
            "trap '' INT TERM HUP; sleep 60 & echo ready; while :; do wait; done",
        ))
        .expect("spawn");
    let mut output = BufReader::new(std::fs::File::from(instance.stdout().expect("stdout")));
    let mut line = String::new();
    output.read_line(&mut line).expect("ready");
    assert_eq!(line, "ready\n");
    assert!(instance.try_wait().expect("running").is_none());

    instance.kill();
    assert_eq!(finish(&instance).signal(), Some(Signal::KILL.as_raw()));
    // The pipe ends only once the background child is gone as well.
    assert_eq!(output.read_line(&mut line).expect("end"), 0);

    let abandoned = portal.spawn(shell("exec sleep 0.2")).expect("spawn");
    drop(abandoned);
    let deadline = Instant::now() + Duration::from_secs(10);
    drop(instance);
    while !portal.exits.processes().is_empty() {
        assert!(Instant::now() < deadline, "an abandoned process is kept");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_missing_portal_and_a_lost_bus_fail_instead_of_waiting() {
    let bus = Bus::start();
    let unserved = Arc::new(Portal::connect(bus.connect()).expect("connection"));
    assert!(unserved.spawn(shell("exit 0")).is_err());

    let (portal, _exposed) = portal(&bus, false);
    let instance = portal.spawn(shell("exec sleep 5")).expect("spawn");
    drop(bus);
    let deadline = Instant::now() + Duration::from_secs(10);
    while instance.try_wait().is_ok() {
        assert!(Instant::now() < deadline, "the lost bus went unnoticed");
        thread::sleep(Duration::from_millis(5));
    }
}
