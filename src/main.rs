mod backup;
mod catalog;
mod cli;
mod completion;
mod doctor;
mod edit;
mod environment;
mod git;
mod git_manage;
mod init;
mod integration;
mod maintenance;
mod platform;
mod remote;
mod restore;
mod safe_fs;
mod scan;
mod server;
mod status;
mod storage;
mod sync;

use clap::Parser;
use cli::{Cli, Commands};
use std::process::ExitCode;

#[derive(Debug)]
pub(crate) struct Error {
    code: u8,
    message: String,
}

impl Error {
    fn config(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }
    fn run(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }
}
type Result<T> = std::result::Result<T, Error>;

fn run(command: Commands) -> Result<u8> {
    match command {
        Commands::Github { command, json } => {
            return Ok(integration::github::run(command).print(json));
        }
        Commands::Orca { command, json } => return Ok(integration::orca::run(command).print(json)),
        Commands::Disk { name, json } => maintenance::run(name, false, false, false, json)?,
        Commands::Clean {
            name,
            all,
            dependencies,
            mode,
        } => {
            if mode.apply && name.is_none() && !all {
                return Err(Error::config(
                    "clean --apply에는 프로젝트 이름 또는 --all이 필요합니다.",
                ));
            }
            maintenance::run(name, true, mode.apply, dependencies, false)?;
        }
        Commands::Update { action } => {
            dev_cli::update::standalone(action).map_err(|e| Error::run(format!("{e:#}")))?
        }
        Commands::Recover { backup, mode } => backup::recover(backup.as_deref(), mode.apply)?,
        Commands::Backup { command } => backup::run(command)?,
        Commands::Git { command } => return git_manage::batch(command),
        Commands::Branch { command } => git_manage::branch(command)?,
        Commands::Worktree { command } => git_manage::worktree(command)?,
        Commands::Dashboard { once } => server::dashboard::run(once)?,
        Commands::Config { name, command } => server::config(name, command)?,
        Commands::Env { command } => environment::run(command)?,
        Commands::Workspace { command } => server::workspace::run(command)?,
        Commands::Completion { shell } => completion::run(shell)?,
        Commands::Up(target) => server::action(target, server::Action::Up)?,
        Commands::Down(target) => server::action(target, server::Action::Down)?,
        Commands::Restart(target) => server::action(target, server::Action::Restart)?,
        Commands::Ps => server::list(false)?,
        Commands::Ports => server::list(true)?,
        Commands::Logs { name, tail, follow } => server::logs(&name, tail, follow)?,
        Commands::Supervise => server::supervise()?,
        Commands::Init {
            root,
            editor,
            dry_run,
        } => init::initialize(root, editor, dry_run)?,
        Commands::Doctor {
            name,
            json,
            fix,
            apply,
            mirror_dir,
            ..
        } => return doctor::run(name.as_deref(), json, fix, apply, mirror_dir.as_deref()),
        Commands::Sync { command } => match command {
            cli::Sync::Export { path, mode } => sync::export(&path, mode.apply)?,
            cli::Sync::Import { path, mode } => sync::import(&path, mode.apply)?,
        },
        Commands::Clone { name, options } => {
            return restore::clone_projects(name.as_deref(), &options);
        }
        Commands::Bootstrap {
            from,
            root,
            editor,
            options,
        } => return sync::bootstrap(from.as_deref(), root, editor, &options),
        Commands::List => catalog::Catalog::load()?.list(),
        Commands::Scan => return scan::run(&catalog::Catalog::load()?),
        Commands::Status { name } => {
            return status::run(&catalog::Catalog::load()?, name.as_deref());
        }
        Commands::Add {
            path,
            name,
            aliases,
            dry_run,
        } => {
            edit::add(&path, name, aliases, dry_run)?;
        }
        Commands::Remove { name, dry_run } => edit::remove(&name, dry_run)?,
        Commands::Open { name, dry_run } => {
            if name.is_none() && !cli::interactive() {
                return Err(Error::config(
                    "사용법: dev open <이름 또는 별칭> [--dry-run]",
                ));
            }
            let catalog = catalog::Catalog::load()?;
            let name = match name {
                Some(name) => name,
                None => cli::select_target(&catalog)?,
            };
            let (key, project) = catalog.lookup(&name)?;
            let path = catalog.path(key);
            project.kind.check(path).map_err(Error::run)?;
            let editor = platform::Editor::find(&catalog.editor).map_err(Error::run)?;
            editor.supports(project.kind).map_err(Error::run)?;
            editor.open(path, dry_run).map_err(Error::run)?;
        }
    }
    Ok(0)
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e)
            if e.use_stderr()
                && std::env::args_os()
                    .nth(1)
                    .is_some_and(|group| ["github", "gh", "orca"].iter().any(|s| group == *s)) =>
        {
            let report = integration::usage_error();
            return ExitCode::from(report.print(std::env::args_os().any(|arg| arg == "--json")));
        }
        // clap normally includes the unexpected argument in its diagnostic.
        Err(e) if e.use_stderr() && std::env::args_os().skip(1).take(2).eq(["env", "set"]) => {
            eprintln!(
                "사용법: dev env set <프로젝트> <키> [--stdin] [--dry-run]. 값은 입력 프롬프트 또는 표준입력으로 전달하세요."
            );
            return ExitCode::from(2);
        }
        Err(e) => e.exit(),
    };
    match run(cli.command) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{}", error.message);
            ExitCode::from(error.code)
        }
    }
}
