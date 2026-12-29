//! `-h`/`--help` and `-V`/`--version`: print something and exit. Pure logic, unit tested without a
//! window. The output stays in English, like log messages.
//!
//! This is also the template for a future command module: a type with `parse`, `run` and its
//! help text, registered in [`crate::Command`].

use std::io::Write;

use telaio_app::cli;

use crate::display_identity;

/// Where `--help` sends people for more. There is no website yet, so it is the repository.
pub const DOCS_URL: &str = "https://github.com/tanisperez/ted";

const TAGLINE: &str = "A fast, lightweight, native text editor.";

/// What an informational option asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Info {
    /// Print the usage summary and exit.
    Help,
    /// Print the version and exit.
    Version,
}

impl Info {
    /// The command asked by an argument, or `None` when it is not one of ours.
    pub fn parse(arg: &str) -> Option<Self> {
        match arg {
            "-h" | "--help" => Some(Info::Help),
            "-V" | "--version" => Some(Info::Version),
            _ => None,
        }
    }

    /// The text to print to stdout, ending in a newline.
    pub fn output(self) -> String {
        match self {
            Info::Help => help_text(),
            Info::Version => format!("{}\n", version_line()),
        }
    }

    /// Prints the output to stdout and returns the exit code.
    pub fn run(self) -> u8 {
        // A closed stdout (`ted --help | head -1`) is not worth a panic.
        let _ = std::io::stdout().write_all(self.output().as_bytes());
        cli::EXIT_SUCCESS
    }
}

/// `ted X.Y.Z`, with the commit of a development build: `ted X.Y.Z-dev (4e74e2d)`.
fn version_line() -> String {
    cli::version_line(&display_identity())
}

/// The `--help` text.
fn help_text() -> String {
    format!(
        "{header}
Usage: ted [OPTIONS] [PATH]...

Arguments:
  [PATH]...  Files to open, each in its own tab, or a folder to open with the
             explorer (`ted .` for the current one); files given with a folder
             open in its tabs. Without any, ted shows the recent files and
             folders. After `--`, every argument is a path.

Options:
  -h, --help     Print this help and exit
  -V, --version  Print the version and exit

To write plugins:
  --new-plugin <DIR>    Make a plugin to start from; its id is the folder's name
  --build-plugin <DIR>  Build the package of the plugin in that folder
  --dev-plugin <DIR>    Open ted with that plugin, and load it again when it is
                        built

Environment variables:
  TED_LOG  Log level for this run: off, error, warn, info, debug or trace

{footer}",
        header = cli::help_header(&display_identity(), TAGLINE),
        footer = cli::help_footer(DOCS_URL),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_flags_ask_for_help() {
        assert_eq!(Info::parse("-h"), Some(Info::Help));
        assert_eq!(Info::parse("--help"), Some(Info::Help));
    }

    #[test]
    fn version_flags_ask_for_the_version() {
        assert_eq!(Info::parse("-V"), Some(Info::Version));
        assert_eq!(Info::parse("--version"), Some(Info::Version));
    }

    #[test]
    fn a_path_or_another_flag_is_not_ours() {
        assert_eq!(Info::parse("/home/me/notes.txt"), None);
        assert_eq!(Info::parse("src/main.rs"), None);
        assert_eq!(Info::parse("-v"), None);
        assert_eq!(Info::parse("--HELP"), None);
    }

    #[test]
    fn the_version_output_is_the_name_and_the_version_label() {
        assert_eq!(
            Info::Version.output(),
            format!("ted {}\n", crate::version_label())
        );
        assert!(Info::Version.output().contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn the_help_lists_every_option_and_variable() {
        let help = Info::Help.output();
        assert!(help.starts_with(&version_line()));
        for needle in [
            "Usage: ted [OPTIONS] [PATH]...",
            "-h, --help",
            "-V, --version",
            "TED_LOG",
            DOCS_URL,
        ] {
            assert!(help.contains(needle), "missing {needle:?}");
        }
        assert!(help.ends_with('\n'));
        assert!(!help.contains('\u{2014}'), "em dash in the help");
    }
}
