//! `--new-plugin` and `--build-plugin`: what the author of a plugin does in the terminal (#235).
//! In English, as the rest of the command line.

use std::process::ExitCode;

use ted_cli::PluginTool;
use ted_plugins::{Version, build, create};

pub fn run(tool: PluginTool) -> ExitCode {
    let Ok(ted) = Version::parse(ted_cli::IDENTITY.version) else {
        return ExitCode::FAILURE;
    };
    let done = match tool {
        PluginTool::New(dir) => create(&dir, &ted).map(|id| {
            let dir = dir.display();
            format!("The plugin {id} is in {dir}. Its README.md says how to build it and try it.")
        }),
        PluginTool::Build(dir) => build(&dir, &ted).map(|path| path.display().to_string()),
    };
    match done {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
