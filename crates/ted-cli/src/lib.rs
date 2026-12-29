//! The command line of ted: the commands that run in the terminal and exit instead of
//! opening the window. No `gpui`, so everything is unit tested without a window.
//!
//! [`start`] reads every argument: `-h`/`--help` and `-V`/`--version` print and exit, an
//! unknown option is a usage error, and everything else is a path to open (after `--`, even
//! what starts with a dash). The app decides what the paths mean (`ted .`, `ted a.txt b.txt`).
//!
//! The options for the authors of plugins take a folder. ted-app runs them ([`PluginTool`]): they
//! need ted-plugins.
//!
//! To add a command:
//! 1. Create a module with its type, a `parse` from one argument, a `run` returning an exit
//!    code and its help text (see [`info`]).
//! 2. Register it in one place: a variant in [`Command`], a line in [`Command::parse`] and one
//!    in [`Command::run`], and mention it in the help of [`info`].
//! 3. Add its tests next to it.

pub mod info;

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::LazyLock;

use telaio_app::AppIdentity;

pub use info::Info;

/// Who ted is, for every piece of `telaio-app` the app and the command line use: the name,
/// the lowercase name of folders and files, the application id (Wayland `app_id`, X11 `WM_CLASS`,
/// Windows AppUserModelID, the same as `codes.tanis.ted.desktop` and the Windows installer
/// shortcut), the version, the environment variable prefix and the repository.
pub const IDENTITY: AppIdentity = AppIdentity {
    name: "ted",
    slug: "ted",
    app_id: "codes.tanis.ted",
    version: env!("CARGO_PKG_VERSION"),
    env_prefix: "TED",
    repository: "https://github.com/tanisperez/ted",
};

/// The short git commit this build was made from, captured by `build.rs` (or taken from the
/// `TED_COMMIT` environment variable at build time). `None` outside a repository, for example
/// a source tarball.
pub const COMMIT: Option<&str> = option_env!("TED_COMMIT");

/// The suffix of the versions between two releases (`0.4.0-dev`), whose builds show their commit.
const DEV_SUFFIX: &str = "-dev";

/// The version as shown to people: `0.4.0-dev (4e74e2d)` for a development build with a known
/// commit, the bare version otherwise. A release is named by its tag, so it never shows a commit.
/// The updater, the release notes link and anything machine readable use the bare version.
pub fn format_version_label(version: &str, commit: Option<&str>) -> String {
    match commit {
        Some(commit) if version.ends_with(DEV_SUFFIX) => format!("{version} ({commit})"),
        _ => version.to_string(),
    }
}

/// [`format_version_label`] of this build.
pub fn version_label() -> &'static str {
    static LABEL: LazyLock<&'static str> = LazyLock::new(|| {
        let label = format_version_label(IDENTITY.version, COMMIT);
        // `AppIdentity` wants a `&'static str`: leaked once, for the life of the process.
        Box::leak(label.into_boxed_str())
    });
    *LABEL
}

/// [`IDENTITY`] with the version label, for what only displays the version (About, the version
/// line). Pass [`IDENTITY`] itself to everything that needs the bare version.
pub fn display_identity() -> AppIdentity {
    AppIdentity {
        version: version_label(),
        ..IDENTITY
    }
}

/// A command line command that runs without opening the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `-h`/`--help` and `-V`/`--version`.
    Info(Info),
    /// An option ted does not know: a usage error.
    Unknown(String),
    /// An option of a plugin without its folder: a usage error.
    NoFolder(&'static str),
}

impl Command {
    /// The command asked by one argument, or `None` when it is a path.
    pub fn parse(arg: &str) -> Option<Self> {
        if let Some(info) = Info::parse(arg) {
            return Some(Command::Info(info));
        }
        // A lone `-` is a file name, as for most tools.
        (arg.starts_with('-') && arg != "-").then(|| Command::Unknown(arg.to_string()))
    }

    /// Runs the command and returns the process exit code.
    pub fn run(self) -> ExitCode {
        let code = match self {
            Command::Info(info) => info.run(),
            Command::Unknown(option) => {
                let _ = std::io::stderr().write_all(unknown_option(&option).as_bytes());
                telaio_app::cli::EXIT_USAGE
            }
            Command::NoFolder(option) => {
                let _ = std::io::stderr().write_all(no_folder(option).as_bytes());
                telaio_app::cli::EXIT_USAGE
            }
        };
        ExitCode::from(code)
    }
}

/// The message of an unknown option, on stderr.
fn unknown_option(option: &str) -> String {
    format!("error: unknown option '{option}'\nRun 'ted --help' to see the options.\n")
}

fn no_folder(option: &str) -> String {
    format!(
        "error: '{option}' needs the folder of a plugin\nRun 'ted --help' to see the options.\n"
    )
}

const NEW_PLUGIN: &str = "--new-plugin";
const BUILD_PLUGIN: &str = "--build-plugin";
const DEV_PLUGIN: &str = "--dev-plugin";

/// What the author of a plugin does with its folder, in the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginTool {
    /// `--new-plugin`: makes one to start from.
    New(PathBuf),
    /// `--build-plugin`: builds its package.
    Build(PathBuf),
}

/// What the window opens with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Open {
    /// In order, none for the empty state.
    pub paths: Vec<PathBuf>,
    /// `--dev-plugin`: the folder of a plugin to load from there, and again when it changes.
    pub dev_plugin: Option<PathBuf>,
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// Print something and exit.
    Command(Command),
    Plugin(PluginTool),
    Open(Open),
}

/// Reads the arguments (without the program name). The first command found wins; `--` ends the
/// options, so `ted -- -notes.txt` opens a file named `-notes.txt`.
pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Launch {
    let mut open = Open::default();
    let mut options = true;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if options {
            if arg == "--" {
                options = false;
                continue;
            }
            let plugin = [NEW_PLUGIN, BUILD_PLUGIN, DEV_PLUGIN];
            if let Some(option) = plugin.into_iter().find(|option| arg == *option) {
                let Some(folder) = args.next().map(PathBuf::from) else {
                    return Launch::Command(Command::NoFolder(option));
                };
                match option {
                    NEW_PLUGIN => return Launch::Plugin(PluginTool::New(folder)),
                    BUILD_PLUGIN => return Launch::Plugin(PluginTool::Build(folder)),
                    _ => open.dev_plugin = Some(folder),
                }
                continue;
            }
            if let Some(command) = arg.to_str().and_then(Command::parse) {
                return Launch::Command(command);
            }
        }
        open.paths.push(PathBuf::from(arg));
    }
    Launch::Open(open)
}

/// What is left for the app once [`start`] has handled the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    Plugin(PluginTool),
    Open(Open),
}

/// Handles the command line before anything else is set up: runs a command and returns its exit
/// code as the error, or returns what the app does.
///
/// On Windows `ted.exe` is a console subsystem binary, so the output goes to the terminal, file or
/// pipe the shell gave it, and the shell waits for the exit code.
pub fn start(args: impl IntoIterator<Item = OsString>) -> Result<Start, ExitCode> {
    match parse_args(args) {
        Launch::Open(open) => Ok(Start::Open(open)),
        Launch::Plugin(tool) => Ok(Start::Plugin(tool)),
        Launch::Command(command) => Err(command.run()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dev_build_shows_its_commit_next_to_the_version() {
        assert_eq!(
            format_version_label("0.4.0-dev", Some("4e74e2d")),
            "0.4.0-dev (4e74e2d)"
        );
        assert_eq!(format_version_label("0.4.0-dev", None), "0.4.0-dev");
    }

    #[test]
    fn a_release_is_named_by_its_tag_only() {
        assert_eq!(format_version_label("0.4.0", Some("4e74e2d")), "0.4.0");
        assert_eq!(
            format_version_label("0.4.0-rc.1", Some("4e74e2d")),
            "0.4.0-rc.1"
        );
        assert_eq!(format_version_label("0.4.0", None), "0.4.0");
    }

    #[test]
    fn the_display_identity_only_changes_the_version() {
        let display = display_identity();
        assert_eq!(display.version, version_label());
        assert_eq!(display.name, IDENTITY.name);
        assert_eq!(display.repository, IDENTITY.repository);
        assert!(version_label().starts_with(IDENTITY.version));
    }

    #[test]
    fn a_path_is_not_a_command_and_a_dash_option_is() {
        assert_eq!(Command::parse("/home/me/notes.txt"), None);
        assert_eq!(Command::parse("-"), None);
        assert_eq!(
            Command::parse("-x"),
            Some(Command::Unknown("-x".to_string()))
        );
    }

    #[test]
    fn the_info_flags_are_commands() {
        assert_eq!(Command::parse("--help"), Some(Command::Info(Info::Help)));
        assert_eq!(Command::parse("-V"), Some(Command::Info(Info::Version)));
    }

    #[test]
    fn start_returns_the_paths_when_there_is_no_command() {
        assert_eq!(
            start(args(&["src", "a.txt"])),
            Ok(Start::Open(paths(&["src", "a.txt"])))
        );
    }

    fn paths(list: &[&str]) -> Open {
        Open {
            paths: list.iter().map(PathBuf::from).collect(),
            dev_plugin: None,
        }
    }

    #[test]
    fn the_folder_of_a_plugin() {
        assert_eq!(
            parse_args(args(&["--new-plugin", "orders"])),
            Launch::Plugin(PluginTool::New("orders".into()))
        );
        assert_eq!(
            parse_args(args(&["--build-plugin", "."])),
            Launch::Plugin(PluginTool::Build(".".into()))
        );
        assert_eq!(
            parse_args(args(&["--dev-plugin", "orders", "shop"])),
            Launch::Open(Open {
                dev_plugin: Some("orders".into()),
                ..paths(&["shop"])
            })
        );
        assert_eq!(
            parse_args(args(&["shop", "--dev-plugin"])),
            Launch::Command(Command::NoFolder("--dev-plugin"))
        );
        assert_eq!(
            parse_args(args(&["--", "--new-plugin"])),
            Launch::Open(paths(&["--new-plugin"]))
        );
    }

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn paths_in_order_and_commands_anywhere() {
        assert_eq!(parse_args(args(&[])), Launch::Open(Open::default()));
        assert_eq!(
            parse_args(args(&[".", "a.txt", "-"])),
            Launch::Open(paths(&[".", "a.txt", "-"]))
        );
        assert_eq!(
            parse_args(args(&["a.txt", "--version"])),
            Launch::Command(Command::Info(Info::Version))
        );
        assert_eq!(
            parse_args(args(&["-h", "--foo"])),
            Launch::Command(Command::Info(Info::Help))
        );
    }

    #[test]
    fn unknown_options_are_errors_unless_after_the_separator() {
        assert_eq!(
            parse_args(args(&["a.txt", "--foo"])),
            Launch::Command(Command::Unknown("--foo".to_string()))
        );
        assert_eq!(
            parse_args(args(&["--", "--foo", "-h"])),
            Launch::Open(paths(&["--foo", "-h"]))
        );
        assert!(unknown_option("--foo").contains("ted --help"));
    }
}
