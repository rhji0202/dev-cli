mod branches;
mod lock;
mod synchronize;
mod worktrees;

use crate::{
    Error, Result,
    catalog::{Catalog, Kind},
    cli::{Branch, Git, Worktree},
    git, platform, safe_fs, status,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub use branches::run as branch;
pub use worktrees::run as worktree;

struct Repo<'a> {
    git: &'a Path,
    path: PathBuf,
}

impl<'a> Repo<'a> {
    fn mutation_lock(&self, apply: bool) -> Result<Option<lock::Guard>> {
        if !apply {
            return Ok(None);
        }
        let common = self.line(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let path = fs::canonicalize(common).map_err(safe_fs::error)?;
        lock::acquire(&path).map(Some).map_err(safe_fs::error)
    }
    fn open(git: &'a Path, path: &Path) -> Result<Self> {
        safe_fs::local_path(path)?;
        if !safe_fs::inspect(path)?.is_some_and(|m| m.is_dir()) {
            return Err(Error::run(format!("저장소 경로 없음: {}", path.display())));
        }
        if safe_fs::metadata(&path.join(".git"))?.is_none() {
            return Err(Error::run(format!(
                "Git 저장소가 아닙니다: {}",
                path.display()
            )));
        }
        let path = fs::canonicalize(path).map_err(safe_fs::error)?;
        git::root(git, &path).map_err(Error::run)?;
        Ok(Self { git, path })
    }

    fn named(catalog: &Catalog, name: &str, git: &'a Path) -> Result<Self> {
        let (name, project) = catalog.lookup(name)?;
        if project.kind != Kind::Repo {
            return Err(Error::run(format!(
                "{name}: workspace에는 Git 작업을 수행할 수 없습니다."
            )));
        }
        Self::open(git, catalog.path(name))
    }

    fn command(&self) -> Command {
        let mut cmd = git::command(self.git, &self.path);
        cmd.args([
            "-c",
            if cfg!(windows) {
                "core.hooksPath=NUL"
            } else {
                "core.hooksPath=/dev/null"
            },
            "-c",
            "submodule.recurse=false",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
        ]);
        cmd
    }

    fn bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        execute(self.command().args(args), args[0])
    }

    fn line(&self, args: &[&str]) -> Result<String> {
        let bytes = self.bytes(args)?;
        let value = std::str::from_utf8(&bytes)
            .map_err(|_| Error::run("Git 출력에 UTF-8이 필요합니다."))?;
        Ok(value.trim_end_matches(['\r', '\n']).into())
    }

    fn records(&self, ignored: bool) -> Result<Vec<u8>> {
        status::records(self.git, &self.path, ignored).map_err(Error::run)
    }

    fn operation(&self) -> Result<Option<&'static str>> {
        let dir = PathBuf::from(self.line(&["rev-parse", "--absolute-git-dir"])?);
        for (file, label) in [
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase/am"),
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
            ("sequencer", "sequencer"),
            ("BISECT_START", "bisect"),
            ("index.lock", "index.lock"),
        ] {
            if safe_fs::metadata(&dir.join(file))?.is_some() {
                return Ok(Some(label));
            }
        }
        Ok(None)
    }

    fn idle(&self) -> Result<()> {
        match self.operation()? {
            Some(op) => Err(Error::run(format!("[보호] {op} 진행 중"))),
            None => Ok(()),
        }
    }

    fn protected(&self, state: &status::Summary<'_>) -> Result<Option<String>> {
        if let Some(op) = self.operation()? {
            return Ok(Some(format!("{op} 진행 중")));
        }
        if state.staged + state.unstaged + state.untracked + state.ignored > 0 {
            return Ok(Some(format!(
                "작업 파일 보존 (staged {}, unstaged {}, untracked {}, ignored {})",
                state.staged, state.unstaged, state.untracked, state.ignored
            )));
        }
        // Git status deliberately omits entries with these index flags.
        if self
            .bytes(&["ls-files", "-v", "-z"])?
            .split(|b| *b == 0)
            .any(|e| {
                e.first()
                    .is_some_and(|b| b.is_ascii_lowercase() || *b == b'S')
            })
        {
            return Ok(Some("assume-unchanged 또는 skip-worktree 파일 보존".into()));
        }
        Ok(None)
    }

    fn clean(&self, ignored: bool) -> Result<()> {
        let records = self.records(ignored)?;
        let state = status::parse(&records).map_err(Error::run)?;
        if let Some(reason) = self.protected(&state)? {
            return Err(Error::run(format!("[보호] {reason}")));
        }
        Ok(())
    }

    fn valid_branch(&self, name: &str) -> Result<()> {
        if name == "@"
            || name.starts_with('-')
            || name.is_empty()
            || name.chars().any(char::is_control)
            || self
                .line(&["check-ref-format", "--branch", name])
                .ok()
                .as_deref()
                != Some(name)
        {
            return Err(Error::config(format!("잘못된 로컬 브랜치 이름: {name:?}")));
        }
        Ok(())
    }

    fn has_branch(&self, name: &str) -> Result<bool> {
        let branches = self.bytes(&[
            "for-each-ref",
            "--format=%(refname:lstrip=2)",
            "refs/heads/",
        ])?;
        let names = branches.split(|b| *b == b'\n');
        if names.clone().any(|b| b == name.as_bytes()) {
            return Ok(true);
        }
        let folded = name.to_lowercase();
        if names
            .filter_map(|s| std::str::from_utf8(s).ok())
            .any(|s| s.to_lowercase() == folded)
        {
            return Err(Error::run(
                "기존 브랜치 이름의 대소문자를 정확히 지정하세요.",
            ));
        }
        Ok(false)
    }
}

fn execute(cmd: &mut Command, label: &str) -> Result<Vec<u8>> {
    let out = platform::capture_streams(cmd, std::time::Duration::from_secs(60), usize::MAX, 0)
        .map_err(Error::run)?;
    if !out.status.success() {
        // Transport diagnostics can contain credentials from the local Git configuration.
        return Err(Error::run(format!("git {label} 실패 ({})", out.status)));
    }
    Ok(out.stdout)
}

// Commands that change refs or files run without a time limit. Stopping Git during a
// checkout leaves updated files, the old HEAD and index.lock behind.
fn mutate(cmd: &mut Command, label: &str) -> Result<()> {
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(safe_fs::error)?;
    if !status.success() {
        return Err(Error::run(format!("git {label} 실패 ({status})")));
    }
    Ok(())
}

fn predicate(cmd: &mut Command, label: &str) -> Result<bool> {
    let out = platform::capture_streams(cmd, std::time::Duration::from_secs(60), usize::MAX, 0)
        .map_err(Error::run)?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error::run(format!("{label} 실패 ({})", out.status))),
    }
}

fn change(cmd: &mut Command, label: &str, apply: bool) -> Result<()> {
    if apply {
        mutate(cmd, label)?;
        println!("[완료] {label}");
    } else {
        println!("[미리보기] {label}");
    }
    Ok(())
}

pub fn batch(command: Git) -> Result<u8> {
    let catalog = Catalog::load()?;
    let (name, sync) = match command {
        Git::Status { name } => (name, None),
        Git::Sync { name, mode } => (name, Some(mode.apply)),
    };
    let selected = name
        .as_ref()
        .map(|name| catalog.lookup(name).map(|(key, _)| key))
        .transpose()?;
    let git = platform::find_tool("git");
    let (mut ok, mut skipped, mut failed) = (0, 0, 0);
    for (key, project) in &catalog.projects {
        if selected.is_some_and(|name| name != key) {
            continue;
        }
        if project.kind == Kind::Workspace {
            println!("{key}\t[건너뜀] workspace");
            skipped += 1;
            continue;
        }
        let outcome = (|| {
            let git = git.as_ref().map_err(Error::run)?;
            let repo = Repo::open(git, catalog.path(key))?;
            if let Some(apply) = sync {
                return synchronize::run(&repo, apply);
            }
            let records = repo.records(false)?;
            let mut summary = status::describe(&status::parse(&records).map_err(Error::run)?)
                .map_err(Error::run)?;
            if let Some(op) = repo.operation()? {
                summary.push_str(&format!("   {op} 진행 중"));
            }
            Ok((false, summary))
        })();
        match outcome {
            Ok((skip, message)) => {
                println!("{key}\t{message}");
                if skip {
                    skipped += 1;
                } else {
                    ok += 1;
                }
            }
            Err(error) => {
                println!("{key}\t[실패] {}", error.message);
                failed += 1;
            }
        }
    }
    println!("요약: 정상 {ok}, 건너뜀 {skipped}, 실패 {failed}");
    Ok(u8::from(failed > 0))
}
