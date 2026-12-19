use super::{Repo, Worktree, branches, change};
use crate::{Error, Result, catalog::Catalog, platform, safe_fs};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Entry {
    pub path: PathBuf,
    pub branch: Option<String>,
    locked: bool,
    prunable: bool,
}

pub(super) fn entries(repo: &Repo<'_>) -> Result<Vec<Entry>> {
    let records = repo.bytes(&["worktree", "list", "--porcelain", "-z"])?;
    let mut trees = Vec::new();
    for field in records.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let field = std::str::from_utf8(field)
            .map_err(|_| Error::run("워크트리 경로와 브랜치에 UTF-8이 필요합니다."))?;
        if let Some(path) = field.strip_prefix("worktree ") {
            trees.push(Entry {
                path: path.into(),
                ..Entry::default()
            });
        } else {
            let tree = trees
                .last_mut()
                .ok_or_else(|| Error::run("워크트리 목록 형식 오류"))?;
            match field.split_once(' ').unwrap_or((field, "")) {
                ("branch", name) => tree.branch = Some(name.into()),
                ("locked", _) => tree.locked = true,
                ("prunable", _) => tree.prunable = true,
                _ => {}
            }
        }
    }
    if trees.is_empty() {
        return Err(Error::run("워크트리 목록이 비어 있습니다."));
    }
    Ok(trees)
}

fn destination(path: &Path) -> Result<PathBuf> {
    use std::path::Component;
    if !path.is_absolute()
        && (path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))))
    {
        return Err(Error::config(
            "드라이브 기준 상대 경로는 사용할 수 없습니다.",
        ));
    }
    for component in path.components() {
        if let Component::Normal(part) = component
            && !part
                .to_str()
                .is_some_and(|s| safe_fs::segment_safe(s) && !safe_fs::protected_component(s))
        {
            return Err(Error::config(
                "정규화 없이 식별할 수 있는 이식 가능한 워크트리 경로가 필요합니다.",
            ));
        }
    }
    let path = safe_fs::absolute(path)?;
    safe_fs::local_path(&path)?;
    safe_fs::inspect(&path)?;
    if path
        .components()
        .any(|c| safe_fs::protected_component(&c.as_os_str().to_string_lossy()))
    {
        return Err(Error::run(
            "Git 관리 경로나 축약 경로를 사용할 수 없습니다.",
        ));
    }
    Ok(path)
}

fn add(repo: &Repo<'_>, path: &Path, branch: &str, new: bool, apply: bool) -> Result<()> {
    let _guard = repo.mutation_lock(apply)?;
    let path = destination(path)?;
    repo.valid_branch(branch)?;
    safe_fs::outside_repo(&path)?;
    if path.exists() || !path.parent().is_some_and(Path::is_dir) {
        return Err(Error::run("기존 상위 폴더 아래의 새 경로가 필요합니다."));
    }
    if entries(repo)?
        .iter()
        .any(|e| safe_fs::key(&e.path) == safe_fs::key(&path))
    {
        return Err(Error::run("이미 등록된 워크트리 경로입니다."));
    }
    if repo.has_branch(branch)? == new {
        return Err(Error::run(if new {
            "이미 존재하는 브랜치입니다."
        } else {
            "로컬 브랜치가 없습니다. 새 브랜치에는 --new를 사용하세요."
        }));
    }
    branches::unused(repo, branch)?;
    repo.clean(false)?;
    let mut cmd = repo.command();
    cmd.args(["worktree", "add"]);
    if new {
        repo.bytes(&["rev-parse", "--verify", "HEAD^{commit}"])?;
        cmd.args(["-b", branch, "--"]).arg(&path).arg("HEAD");
    } else {
        cmd.arg("--").arg(&path).arg(branch);
    }
    change(
        &mut cmd,
        &format!("워크트리 추가: {} ({branch})", path.display()),
        apply,
    )
}

fn canonical(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|e| Error::run(format!("{}: {e}", path.display())))
}

fn admin_dir(repo: &Repo<'_>, flag: &str) -> Result<PathBuf> {
    let path = PathBuf::from(repo.line(&["rev-parse", "--path-format=absolute", flag])?);
    safe_fs::inspect(&path)?;
    canonical(&path)
}

fn verify_owner(repo: &Repo<'_>, target: &Repo<'_>) -> Result<()> {
    let common = admin_dir(repo, "--git-common-dir")?;
    let admin = admin_dir(target, "--git-dir")?;
    if admin_dir(target, "--git-common-dir")? != common
        || admin.parent() != Some(common.join("worktrees").as_path())
    {
        return Err(Error::run("[보호] 이 저장소의 연결 워크트리가 아닙니다."));
    }
    let pointer = target.path.join(".git");
    if !safe_fs::metadata(&pointer)?.is_some_and(|m| m.is_file()) {
        return Err(Error::run("[보호] 연결 워크트리의 .git 파일이 필요합니다."));
    }
    let backlink = admin.join("gitdir");
    safe_fs::inspect(&backlink)?;
    let value = fs::read_to_string(backlink).map_err(safe_fs::error)?;
    let recorded = admin.join(value.trim_end_matches(['\r', '\n']));
    if canonical(&recorded)? != canonical(&pointer)? {
        return Err(Error::run("[보호] 워크트리의 역방향 연결 경로가 다릅니다."));
    }
    Ok(())
}

// Check the filesystem as well as Git's ignored/untracked inventory before deletion.
fn verify_contents(repo: &Repo<'_>) -> Result<()> {
    let index = repo.bytes(&["ls-files", "-z"])?;
    let tracked: HashSet<PathBuf> = std::str::from_utf8(&index)
        .map_err(|_| Error::run("UTF-8 파일 경로가 필요합니다."))?
        .split('\0')
        .map(PathBuf::from)
        .collect();
    let mut dirs = vec![repo.path.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).map_err(safe_fs::error)? {
            let path = entry.map_err(safe_fs::error)?.path();
            let relative = path
                .strip_prefix(&repo.path)
                .map_err(|e| Error::run(e.to_string()))?;
            if relative == Path::new(".git") {
                continue;
            }
            let meta = safe_fs::metadata(&path)?
                .ok_or_else(|| Error::run("검사 도중 파일이 변경되었습니다."))?;
            if meta.is_dir() {
                dirs.push(path);
            } else if !meta.is_file() || !tracked.contains(relative) {
                return Err(Error::run(format!(
                    "[보호] 추적되지 않은 파일 또는 특수 파일: {}",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

fn remove(repo: &Repo<'_>, path: &Path, apply: bool) -> Result<()> {
    let _guard = repo.mutation_lock(apply)?;
    let path = destination(path)?;
    let trees = entries(repo)?;
    let (index, entry) = trees
        .iter()
        .enumerate()
        .find(|(_, e)| safe_fs::key(&e.path) == safe_fs::key(&path))
        .ok_or_else(|| {
            Error::run("[보호] 이 저장소에 등록된 정확한 워크트리 경로가 필요합니다.")
        })?;
    if index == 0 {
        return Err(Error::run("[보호] 기본 워크트리입니다."));
    }
    if entry.locked || entry.prunable {
        return Err(Error::run("[보호] 잠겼거나 경로가 누락된 워크트리입니다."));
    }
    if canonical(&entry.path)? != canonical(&path)? {
        return Err(Error::run("[보호] 등록된 실제 경로가 다릅니다."));
    }
    if let Some(parent) = path.parent() {
        safe_fs::outside_repo(parent)?;
    }
    let target = Repo::open(repo.git, &path)?;
    verify_owner(repo, &target)?;
    target.clean(true)?;
    verify_contents(&target)?;
    if entry.branch.is_none()
        && target
            .line(&[
                "for-each-ref",
                "--count=1",
                "--contains=HEAD",
                "--format=%(refname)",
                "refs/heads/",
            ])?
            .is_empty()
    {
        return Err(Error::run(
            "[보호] detached HEAD 커밋을 먼저 로컬 브랜치로 보존하세요.",
        ));
    }
    change(
        repo.command().args(["worktree", "remove", "--"]).arg(&path),
        &format!("워크트리 제거 (브랜치 보존): {}", path.display()),
        apply,
    )
}

pub fn run(command: Worktree) -> Result<()> {
    let catalog = Catalog::load()?;
    let git = platform::find_tool("git").map_err(Error::run)?;
    let name = match &command {
        Worktree::List { name } | Worktree::Add { name, .. } | Worktree::Remove { name, .. } => {
            name
        }
    };
    let repo = Repo::named(&catalog, name, &git)?;
    match command {
        Worktree::List { .. } => {
            for (i, tree) in entries(&repo)?.iter().enumerate() {
                println!(
                    "{}\t{}\t{}{}{}",
                    if i == 0 { "기본" } else { "연결" },
                    tree.path.display(),
                    tree.branch.as_deref().unwrap_or("detached/bare"),
                    if tree.locked { "   잠김" } else { "" },
                    if tree.prunable {
                        "   경로 누락"
                    } else {
                        ""
                    }
                );
            }
            Ok(())
        }
        Worktree::Add {
            path,
            branch,
            new,
            mode,
            ..
        } => add(&repo, &path, &branch, new, mode.apply),
        Worktree::Remove { path, mode, .. } => remove(&repo, &path, mode.apply),
    }
}
