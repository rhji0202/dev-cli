use crate::{
    Result,
    cli::{Cli, Shell},
    safe_fs::error,
};
use clap::{Command, CommandFactory};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::{self, Write},
};

// PowerShell needs to distinguish positional values from subcommands
// (e.g. "dev config <project> set --program").
#[derive(Default, Serialize)]
struct Candidates {
    commands: BTreeMap<String, Candidates>,
    options: Vec<String>,
    valued: Vec<String>,
    required: usize,
    choices: Vec<String>,
}

fn candidates(command: &Command) -> Candidates {
    let mut result = Candidates::default();
    for arg in command.get_arguments().filter(|a| !a.is_hide_set()) {
        if arg.is_positional() {
            result.required += usize::from(arg.is_required_set());
            result.choices.extend(
                arg.get_possible_values()
                    .iter()
                    .map(|v| v.get_name().to_owned()),
            );
        }
        for flag in arg
            .get_long()
            .map(|s| format!("--{s}"))
            .into_iter()
            .chain(arg.get_short().map(|c| format!("-{c}")))
        {
            if arg.get_action().takes_values() {
                result.valued.push(flag.clone());
            }
            result.options.push(flag);
        }
    }
    for child in command.get_subcommands().filter(|c| !c.is_hide_set()) {
        for name in std::iter::once(child.get_name()).chain(child.get_visible_aliases()) {
            result.commands.insert(name.to_owned(), candidates(child));
        }
    }
    result
}

pub fn run(shell: Shell) -> Result<()> {
    let mut command = Cli::command();
    let mut out = io::stdout().lock();
    match shell {
        Shell::Zsh => {
            let mut script = Vec::new();
            clap_complete::generate(clap_complete::Shell::Zsh, &mut command, "dev", &mut script);
            // clap_complete also writes hidden options, one per line.
            for line in script.split_inclusive(|b| *b == b'\n') {
                if !line.windows(8).any(|w| w == b"--apply[") {
                    out.write_all(line).map_err(error)?;
                }
            }
        }
        Shell::Powershell => {
            command.build();
            let tree = serde_json::to_string(&candidates(&command))
                .map_err(io::Error::other)
                .map_err(error)?;
            let script = include_str!("completion.ps1").replace("#COMMAND_TREE#", &tree);
            out.write_all(script.as_bytes()).map_err(error)?;
        }
    }
    Ok(())
}
