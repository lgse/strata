// SPDX-License-Identifier: MIT

use std::{
    ffi::{OsStr, OsString},
    io::ErrorKind,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Mutex, PoisonError, mpsc},
};

use rune::Tx;
use strata_core::i18n::tr;
use strata_fs::services::{UNEXPECTED_SYSTEM_ERROR, io_error_detail};

use crate::{App, slots::Later};

pub(super) const PREFERRED_LAUNCHER: &str = "xdg-terminal-exec";
const X_TERMINAL_EMULATOR: &str = "x-terminal-emulator";
pub(crate) const OMARCHY_PRESENTATION_LAUNCHER: &str =
    "omarchy-launch-floating-terminal-with-presentation";

const GHOSTTY: &str = "ghostty";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectoryStyle {
    Joined(&'static str),
    Separate(&'static str),
    Inherited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExecStyle {
    Separator,
    Flag(&'static str),
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KnownTerminal {
    program: &'static str,
    leading: &'static [&'static str],
    directory: DirectoryStyle,
    exec: ExecStyle,
}

const KNOWN_TERMINALS: &[KnownTerminal] = &[
    KnownTerminal {
        program: PREFERRED_LAUNCHER,
        leading: &[],
        directory: DirectoryStyle::Joined("--dir="),
        exec: ExecStyle::Separator,
    },
    KnownTerminal {
        program: X_TERMINAL_EMULATOR,
        leading: &[],
        directory: DirectoryStyle::Inherited,
        exec: ExecStyle::Flag("-e"),
    },
    KnownTerminal {
        program: "konsole",
        leading: &[],
        directory: DirectoryStyle::Separate("--workdir"),
        exec: ExecStyle::Flag("-e"),
    },
    KnownTerminal {
        program: "gnome-terminal",
        leading: &[],
        directory: DirectoryStyle::Joined("--working-directory="),
        exec: ExecStyle::Separator,
    },
    KnownTerminal {
        program: "xfce4-terminal",
        leading: &[],
        directory: DirectoryStyle::Separate("--working-directory"),
        exec: ExecStyle::Flag("-x"),
    },
    KnownTerminal {
        program: "kitty",
        leading: &[],
        directory: DirectoryStyle::Separate("--working-directory"),
        exec: ExecStyle::Separator,
    },
    KnownTerminal {
        program: GHOSTTY,
        leading: &[],
        directory: DirectoryStyle::Joined("--working-directory="),
        exec: ExecStyle::Flag("-e"),
    },
    KnownTerminal {
        program: "alacritty",
        leading: &[],
        directory: DirectoryStyle::Separate("--working-directory"),
        exec: ExecStyle::Flag("-e"),
    },
    KnownTerminal {
        program: "foot",
        leading: &[],
        directory: DirectoryStyle::Separate("--working-directory"),
        exec: ExecStyle::Direct,
    },
    KnownTerminal {
        program: "wezterm",
        leading: &["start"],
        directory: DirectoryStyle::Separate("--cwd"),
        exec: ExecStyle::Separator,
    },
    KnownTerminal {
        program: "tilix",
        leading: &[],
        directory: DirectoryStyle::Separate("--working-directory"),
        exec: ExecStyle::Flag("-e"),
    },
    KnownTerminal {
        program: "terminator",
        leading: &[],
        directory: DirectoryStyle::Separate("--working-directory"),
        exec: ExecStyle::Flag("-x"),
    },
    KnownTerminal {
        program: "xterm",
        leading: &[],
        directory: DirectoryStyle::Inherited,
        exec: ExecStyle::Flag("-e"),
    },
    KnownTerminal {
        program: "st",
        leading: &[],
        directory: DirectoryStyle::Inherited,
        exec: ExecStyle::Flag("-e"),
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Emulator {
    program: OsString,
    leading: Vec<OsString>,
    directory: DirectoryStyle,
    exec: ExecStyle,
    search_path: Option<OsString>,
}

impl Emulator {
    pub(crate) fn resolve(preferred: Option<&OsStr>) -> Option<Self> {
        Self::resolve_with(
            std::env::var_os("PATH").as_deref(),
            std::env::var_os("TERMINAL").as_deref(),
            preferred,
        )
    }

    /// Resolution order: the preferred command line, `$TERMINAL`, the first
    /// known terminal on `PATH`. A preference always resolves, even to a
    /// program that is missing, so its launch error names what the user chose
    /// instead of silently opening another terminal.
    pub(crate) fn resolve_with(
        path_var: Option<&OsStr>,
        terminal_var: Option<&OsStr>,
        preferred: Option<&OsStr>,
    ) -> Option<Self> {
        if let Some(chosen) = preferred.and_then(|text| chosen_terminal(path_var, text)) {
            return Some(chosen);
        }
        if let Some(explicit) = explicit_terminal(path_var, terminal_var) {
            return Some(explicit);
        }
        KNOWN_TERMINALS.iter().find_map(|known| {
            find_on_path(path_var, known.program)
                .map(|program| Self::known(program, known, path_var))
        })
    }

    fn known(program: OsString, known: &KnownTerminal, path_var: Option<&OsStr>) -> Self {
        Self {
            program,
            leading: known.leading.iter().map(OsString::from).collect(),
            directory: known.directory,
            exec: known.exec,
            search_path: path_var.map(OsStr::to_owned),
        }
    }

    pub(crate) fn program(&self) -> &OsStr {
        &self.program
    }

    fn base(&self, action: Option<&str>) -> Command {
        let mut command = Command::new(&self.program);
        command.args(action);
        command.args(&self.leading);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        strata_fs::child_environment::restore_command(&mut command);
        command
    }

    /// Ghostty itself when xdg-terminal-exec would start it from its stock
    /// entry, which a running single-instance Ghostty takes over without the
    /// folder.
    pub(crate) fn for_directories(self) -> Self {
        self.launcher_ghostty().unwrap_or(self)
    }

    pub(crate) fn directory_command(&self, path: &Path) -> Command {
        let action = (self.is_named(GHOSTTY) && ghostty_has_new_window(&self.program))
            .then_some("+new-window");
        let mut command = self.base(action);
        command.current_dir(path);
        match self.directory {
            DirectoryStyle::Joined(prefix) => {
                let mut argument = OsString::from(prefix);
                argument.push(path);
                command.arg(argument);
            }
            DirectoryStyle::Separate(flag) => {
                command.arg(flag).arg(path);
            }
            DirectoryStyle::Inherited => {}
        }
        command
    }

    pub(crate) fn exec_command<S: AsRef<OsStr>>(&self, argv: &[S]) -> Command {
        let mut command = self.base(None);
        match self.exec {
            ExecStyle::Separator => {
                command.arg("--");
            }
            ExecStyle::Flag(flag) => {
                command.arg(flag);
            }
            ExecStyle::Direct => {}
        }
        command.args(argv);
        command
    }

    fn is_named(&self, name: &str) -> bool {
        Path::new(&self.program).file_name() == Some(OsStr::new(name))
    }

    fn launcher_ghostty(&self) -> Option<Self> {
        let plain_launcher = self.is_named(PREFERRED_LAUNCHER) && self.leading.is_empty();
        if !plain_launcher || !launcher_prints_command(&self.program) {
            return None;
        }
        let launch = self.launcher_command()?;
        if !is_stock_ghostty_launch(&launch) {
            return None;
        }
        let known = KNOWN_TERMINALS
            .iter()
            .find(|known| known.program == GHOSTTY)?;
        let program = find_on_path(self.search_path.as_deref(), &launch[0])?;
        ghostty_has_new_window(&program)
            .then(|| Self::known(program, known, self.search_path.as_deref()))
    }

    fn launcher_command(&self) -> Option<Vec<String>> {
        let mut command = Command::new(&self.program);
        command
            .arg("--print-cmd")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        strata_fs::child_environment::restore_command(&mut command);
        let output = command.output().ok()?;
        let launch = String::from_utf8(output.stdout).ok()?;
        output
            .status
            .success()
            .then(|| launch.lines().map(str::to_owned).collect())
    }

    pub(crate) fn launch_failure(&self, error: &std::io::Error) -> String {
        let program = self.program.to_string_lossy();
        if error.kind() == ErrorKind::NotFound {
            return rust_i18n::t!(
                "Terminal “%{program}” was not found on your PATH",
                program = program
            )
            .into_owned();
        }
        rust_i18n::t!(
            "Terminal “%{program}” could not be started: %{error}",
            program = program,
            error = io_error_detail(error)
        )
        .into_owned()
    }
}

/// Omarchy's own launcher for its maintenance commands: a floating terminal
/// that keeps the output open until a key is pressed, even after a failure.
pub(crate) fn omarchy_presentation_command(
    path_var: Option<&OsStr>,
    command: &str,
) -> Option<Command> {
    let launcher = find_on_path(path_var, OMARCHY_PRESENTATION_LAUNCHER)?;
    let mut launch = Command::new(launcher);
    launch
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    strata_fs::child_environment::restore_command(&mut launch);
    Some(launch)
}

pub(crate) fn no_terminal_message() -> String {
    let fallbacks = KNOWN_TERMINALS
        .iter()
        .filter(|known| known.program != PREFERRED_LAUNCHER && known.program != X_TERMINAL_EMULATOR)
        .map(|known| known.program)
        .collect::<Vec<_>>()
        .join(", ");
    let fallbacks = format!("\n{fallbacks}");
    rust_i18n::t!(
        "No terminal emulator was found. Install “%{PREFERRED_LAUNCHER}” with a configured ~/.config/xdg-terminals.list, set $TERMINAL, or install one of: %{fallbacks}",
        PREFERRED_LAUNCHER = PREFERRED_LAUNCHER,
        fallbacks = fallbacks
    )
    .into_owned()
}

pub(crate) fn spawn_reaped(
    later: Later<App>,
    start: impl FnOnce() -> Result<Child, String> + Send + 'static,
    on_error: fn(&mut App, String),
) {
    let answered = spawn_reaped_receiver(start);
    glib::MainContext::default().spawn_local(async move {
        let started = gio::spawn_blocking(move || answered.recv()).await;
        let detail = match started {
            Ok(Ok(Ok(()))) => return,
            Ok(Ok(Err(detail))) => detail,
            Ok(Err(_)) | Err(_) => tr(UNEXPECTED_SYSTEM_ERROR),
        };
        later.then(move |app: &mut App, _: &mut Tx| {
            on_error(app, detail);
            true
        });
    });
}

pub(super) fn spawn_reaped_receiver(
    start: impl FnOnce() -> Result<Child, String> + Send + 'static,
) -> mpsc::Receiver<Result<(), String>> {
    let (answer, answered) = mpsc::channel();
    let reaper = std::thread::Builder::new()
        .name("process-reaper".into())
        .spawn(move || match start() {
            Ok(mut child) => {
                let _ = answer.send(Ok(()));
                if let Err(error) = child.wait() {
                    tracing::warn!(%error, pid = child.id(), "unable to reap child process");
                }
            }
            Err(error) => {
                let _ = answer.send(Err(error));
            }
        });
    if let Err(error) = reaper {
        tracing::warn!(%error, "unable to start reaper thread");
    }
    answered
}

/// The command line a terminal preference chooses, if any: the custom text
/// for `"custom"`, the program name for a list choice, nothing for `"auto"`
/// or for a custom command left blank.
pub(crate) fn preferred_command(terminal: &str, custom_command: &str) -> Option<OsString> {
    match terminal {
        "custom" => {
            let command = custom_command.trim();
            (!command.is_empty()).then(|| OsString::from(command))
        }
        "auto" | "" => None,
        program => Some(OsString::from(program)),
    }
}

/// The known terminals currently executable on `PATH`, in preference order.
pub(crate) fn installed_known(path_var: Option<&OsStr>) -> Vec<&'static str> {
    KNOWN_TERMINALS
        .iter()
        .filter(|known| find_on_path(path_var, known.program).is_some())
        .map(|known| known.program)
        .collect()
}

/// The user's choice, parsed like `$TERMINAL`. Text that shell parsing
/// rejects still resolves, to the text itself, so the launch error names it.
fn chosen_terminal(path_var: Option<&OsStr>, text: &OsStr) -> Option<Emulator> {
    let trimmed = text.to_str()?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        explicit_terminal(path_var, Some(text)).unwrap_or_else(|| Emulator {
            program: OsString::from(trimmed),
            leading: Vec::new(),
            directory: DirectoryStyle::Inherited,
            exec: ExecStyle::Flag("-e"),
            search_path: path_var.map(OsStr::to_owned),
        }),
    )
}

fn explicit_terminal(path_var: Option<&OsStr>, terminal_var: Option<&OsStr>) -> Option<Emulator> {
    let text = terminal_var.and_then(OsStr::to_str)?;
    let mut words = glib::shell_parse_argv(text).ok()?.into_iter();
    let program = words.next()?;
    let file_name = Path::new(&program).file_name()?.to_str()?;
    let known = KNOWN_TERMINALS
        .iter()
        .find(|known| known.program == file_name);
    let leading = known
        .into_iter()
        .flat_map(|known| known.leading.iter().map(OsString::from))
        .chain(words)
        .collect();
    Some(Emulator {
        search_path: path_var.map(OsStr::to_owned),
        program: find_on_path(path_var, program.to_str()?).unwrap_or(program),
        leading,
        directory: known
            .map(|known| known.directory)
            .unwrap_or(DirectoryStyle::Inherited),
        exec: known
            .map(|known| known.exec)
            .unwrap_or(ExecStyle::Flag("-e")),
    })
}

fn ghostty_has_new_window(program: &OsStr) -> bool {
    static PROBED: Mutex<Vec<(OsString, bool)>> = Mutex::new(Vec::new());
    let mut probed = PROBED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, supported)) = probed.iter().find(|(probed, _)| probed == program) {
        return *supported;
    }
    let supported = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| {
            ghostty_version_has_new_window(&String::from_utf8_lossy(&output.stdout))
        });
    probed.push((program.to_owned(), supported));
    supported
}

/// Releases before 0.13 discard unknown options and would open a terminal
/// instead of printing, so only a launcher that names the option is asked.
fn launcher_prints_command(program: &OsStr) -> bool {
    const OPTION: &[u8] = b"--print-cmd";
    std::fs::read(program).is_ok_and(|launcher| {
        launcher
            .windows(OPTION.len())
            .any(|window| window == OPTION)
    })
}

/// Ghostty's own desktop entry passes at most the single-instance flag; custom
/// entries and sandboxed launches keep the launcher.
fn is_stock_ghostty_launch(launch: &[String]) -> bool {
    let Some((program, options)) = launch.split_first() else {
        return false;
    };
    Path::new(program).file_name() == Some(OsStr::new(GHOSTTY))
        && options
            .iter()
            .all(|option| option == "--gtk-single-instance=true")
}

fn ghostty_version_has_new_window(version_output: &str) -> bool {
    let Some(version) = version_output
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("Ghostty "))
    else {
        return false;
    };
    let mut numbers = version
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u32>().ok());
    match (numbers.next().flatten(), numbers.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor) >= (1, 3),
        _ => false,
    }
}

fn find_on_path(path_var: Option<&OsStr>, program: &str) -> Option<OsString> {
    if program.contains('/') {
        return is_executable(Path::new(program))
            .then(|| std::path::absolute(program).ok())
            .flatten()
            .map(|path| path.into_os_string());
    }
    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if is_executable(&dir.join(program)) {
            return std::path::absolute(dir.join(program))
                .ok()
                .map(|path| path.into_os_string());
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    strata_core::util::ui_thread::assert_off();
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
