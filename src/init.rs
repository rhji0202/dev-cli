use crate::{
    Error, Result,
    catalog::{self, Kind, Local, Project, Projects},
    cli, edit, remote,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error::run(format!("{}: {e}", path.display()))),
    }
}

fn create(path: &Path, data: &impl Serialize) -> Result<()> {
    let contents = toml::to_string_pretty(data).map_err(|e| Error::config(e.to_string()))?;
    let err = |e| Error::run(format!("{}: {e}", path.display()));
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(err)?;
    file.write_all(contents.as_bytes()).map_err(err)?;
    file.as_file().sync_all().map_err(err)?;
    match file.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(err(e.error)),
    }
}

pub(crate) fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(crate) fn ignored(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "node_modules"
                | "target"
                | "build"
                | "dist"
                | "out"
                | "vendor"
                | "venv"
                | "__pycache__"
                | "coverage"
                | "pods"
                | "deriveddata"
        )
}

fn discover(dir: &Path, depth: usize, found: &mut Vec<(PathBuf, Kind)>) -> std::io::Result<()> {
    let metadata = fs::symlink_metadata(dir)?;
    if link(&metadata) {
        return Ok(());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if depth > 0 && metadata.file_attributes() & 0x2 != 0 {
            return Ok(());
        }
    }
    if metadata.is_file() {
        if catalog::workspace_path(dir) {
            found.push((dir.to_owned(), Kind::Workspace));
        }
    } else if metadata.is_dir() {
        match fs::symlink_metadata(dir.join(".git")) {
            Ok(m) if !link(&m) && (m.is_file() || m.is_dir()) => {
                found.push((dir.to_owned(), Kind::Repo));
                return Ok(());
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        if depth < 3 {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if !ignored(&entry.file_name().to_string_lossy())
                    && let Err(e) = discover(&entry.path(), depth + 1, found)
                {
                    eprintln!("탐색 건너뜀 {}: {e}", entry.path().display());
                }
            }
        }
    }
    Ok(())
}

fn selection(s: &str, count: usize) -> Option<BTreeSet<usize>> {
    if s == "*" {
        return Some((0..count).collect());
    }
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|n| {
            n.parse::<usize>()
                .ok()?
                .checked_sub(1)
                .filter(|i| *i < count)
        })
        .collect()
}

fn choose_projects(root: &Path) -> Result<BTreeMap<String, Project>> {
    let mut found = Vec::new();
    discover(root, 0, &mut found).map_err(|e| Error::run(format!("{}: {e}", root.display())))?;
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut choices = Vec::new();
    let mut used = BTreeSet::new();
    for (path, kind) in found {
        let relative = path.strip_prefix(root).unwrap();
        let relative = if relative.as_os_str().is_empty() {
            ".".to_owned()
        } else {
            relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        };
        let base = match kind {
            Kind::Repo => path.file_name(),
            Kind::Workspace => path.file_stem(),
        }
        .and_then(|s| s.to_str())
        .unwrap_or("project");
        if catalog::portable_path(&relative).is_err() || !catalog::valid_name(base) {
            eprintln!("설정에 사용할 수 없는 이름 또는 경로: {}", path.display());
            continue;
        }
        let mut name = base.to_owned();
        let mut suffix = 2;
        while !used.insert(name.to_lowercase()) {
            name = format!("{base}-{suffix}");
            suffix += 1;
        }
        println!("{:>3}. {name}  {kind}  {relative}", choices.len() + 1);
        choices.push((
            name,
            Project {
                remote: None,
                kind,
                path: relative,
                aliases: vec![],
                tools: vec![],
            },
        ));
    }
    if choices.is_empty() {
        println!("발견된 후보가 없습니다.");
        return Ok(BTreeMap::new());
    }
    let selected = loop {
        let raw = cli::prompt("저장할 번호를 공백/쉼표로 구분하세요 (* 전체, Enter 선택 없음):")?;
        if let Some(indices) = selection(&raw, choices.len()) {
            break indices;
        }
        eprintln!("목록 안의 번호를 입력하세요.");
    };
    Ok(choices
        .into_iter()
        .enumerate()
        .filter_map(|(i, p)| selected.contains(&i).then_some(p))
        .map(|(name, project)| {
            let project = with_remote(root, &name, project);
            (name, project)
        })
        .collect())
}

fn with_remote(root: &Path, name: &str, mut project: Project) -> Project {
    if project.kind == Kind::Repo {
        let remote = remote::discover(&root.join(&project.path));
        println!("{name}  {}", edit::remote_message(&remote));
        project.remote = remote.ok();
    }
    project
}

pub fn initialize(root: Option<PathBuf>, editor: Option<String>, dry: bool) -> Result<()> {
    let dir = catalog::config_dir()?;
    let local_path = dir.join("local.toml");
    let projects_path = dir.join("projects.toml");
    let has_local = exists(&local_path)?;
    let has_projects = exists(&projects_path)?;
    println!(
        "공통 목록: {}\n장치 설정: {}",
        projects_path.display(),
        local_path.display()
    );
    if has_local && has_projects {
        println!("기존 설정을 보존했습니다.");
        return Ok(());
    }
    let batch = root.is_some() && editor.is_some();
    let tty = cli::interactive();
    if !has_local && !batch && !tty {
        return Err(Error::config(
            "비대화형 초기화: dev init --root <경로> --editor code",
        ));
    }
    let local = if has_local {
        None
    } else {
        let root = match root {
            Some(root) => root,
            None => {
                let suggested = catalog::home()?.join("dev");
                let default = if suggested.is_dir() {
                    suggested
                } else {
                    env::current_dir().map_err(|e| Error::run(e.to_string()))?
                };
                let answer = cli::prompt(&format!("개발 루트 [{}]:", default.display()))?;
                if answer.is_empty() {
                    default
                } else {
                    answer.into()
                }
            }
        };
        let root = if root.starts_with("~") {
            catalog::device_path(&root, None)?
        } else {
            std::path::absolute(&root).map_err(|e| Error::config(e.to_string()))?
        };
        fs::read_dir(&root)
            .map_err(|e| Error::config(format!("개발 루트 {}: {e}", root.display())))?;
        let editor = match editor {
            Some(s) => s,
            None => {
                let answer = cli::prompt("편집기 [code]:")?;
                if answer.is_empty() {
                    "code".to_owned()
                } else {
                    answer
                }
            }
        };
        catalog::check_editor(&editor)?;
        Some(Local {
            root,
            editor,
            paths: BTreeMap::new(),
            legacy_paths: BTreeMap::new(),
        })
    };
    let projects = if has_projects {
        None
    } else {
        let entries = if tty && !batch {
            let root = match &local {
                Some(local) => local.root.clone(),
                None => {
                    let local: Local = catalog::read(&local_path)?;
                    catalog::device_path(&local.root, None)?
                }
            };
            choose_projects(&root)?
        } else {
            BTreeMap::new()
        };
        Some(Projects {
            version: 1,
            projects: entries,
        })
    };
    if dry {
        for (needed, path) in [
            (local.is_some(), &local_path),
            (projects.is_some(), &projects_path),
        ] {
            if needed {
                println!("[dry-run] 생성: {}", path.display());
            }
        }
        return Ok(());
    }
    fs::create_dir_all(&dir).map_err(|e| Error::run(format!("{}: {e}", dir.display())))?;
    if let Some(local) = local {
        create(&local_path, &local)?;
    }
    if let Some(projects) = projects {
        create(&projects_path, &projects)?;
    }
    println!("초기화했습니다. projects.toml에서 대상을 추가하거나 수정하세요.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_depth_exclusions_workspaces_and_git_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for p in [
            "한 글/repo/.git",
            "한 글/repo/inner/.git",
            "a/b/three/.git",
            "c/d/e/four/.git",
            "node_modules/dep/.git",
            ".hidden/r/.git",
            "build/r/.git",
            "tree",
        ] {
            fs::create_dir_all(root.join(p)).unwrap();
        }
        fs::write(root.join("tree/.git"), "gitdir: main").unwrap();
        fs::write(root.join("한 글/demo.code-workspace"), "{}").unwrap();
        let mut found = vec![];
        discover(root, 0, &mut found).unwrap();
        let paths: BTreeSet<_> = found.into_iter().map(|(p, _)| p).collect();
        assert_eq!(
            paths,
            [
                "한 글/repo",
                "a/b/three",
                "tree",
                "한 글/demo.code-workspace"
            ]
            .map(|p| root.join(p))
            .into()
        );
    }
    #[test]
    fn selected_repositories_keep_their_origin() {
        let temp = tempfile::tempdir().unwrap();
        for (dir, config) in [
            (
                "ssh",
                "[remote \"origin\"]\n\turl = git@github.com:example/widget.git\n",
            ),
            ("none", ""),
        ] {
            let git = temp.path().join(dir).join(".git");
            fs::create_dir_all(git.join("objects")).unwrap();
            fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
            fs::write(git.join("config"), config).unwrap();
        }
        let remote = |path: &str| {
            let project = Project {
                remote: None,
                kind: Kind::Repo,
                path: path.into(),
                aliases: vec![],
                tools: vec![],
            };
            with_remote(temp.path(), path, project).remote
        };
        assert_eq!(
            remote("ssh").as_deref(),
            Some("https://github.com/example/widget.git")
        );
        assert_eq!(remote("none"), None);
    }
    #[test]
    fn validate_multi_selection() {
        assert_eq!(selection("3, 1 1", 3), Some([0, 2].into()));
        assert_eq!(selection("", 2), Some(BTreeSet::new()));
        assert_eq!(selection("*", 2), Some([0, 1].into()));
        for bad in ["0", "1,4", "abc"] {
            assert_eq!(selection(bad, 3), None);
        }
    }
}
