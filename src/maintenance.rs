mod listing;
use crate::{
    Error, Result,
    catalog::{self, Catalog, Kind},
    remote,
    safe_fs::{self, error},
    server, storage,
};
use listing::{Id, file_info};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Default, Serialize)]
struct Project {
    name: String,
    path: PathBuf,
    bytes: u64,
    categories: BTreeMap<&'static str, u64>,
    cleanable_bytes: u64,
    partial: bool,
    skipped: Vec<String>,
    candidates: Vec<Item>,
}
#[derive(Serialize)]
struct Item {
    path: PathBuf,
    bytes: u64,
    reason: &'static str,
    #[serde(skip)]
    identity: Id,
}
#[derive(Serialize)]
struct Report {
    total_bytes: u64,
    cleanable_bytes: u64,
    partial: bool,
    projects: Vec<Project>,
}

fn category(rel: &Path) -> Option<&'static str> {
    if rel
        .iter()
        .any(|p| p.to_string_lossy().starts_with(".dev-clean-recovery-"))
    {
        return None;
    }
    if rel.starts_with(".git") {
        Some("Git metadata")
    } else if rel.starts_with("target") {
        Some("Cargo target")
    } else if rel.starts_with("node_modules") {
        Some("node_modules")
    } else if rel.starts_with(".venv") {
        Some(".venv")
    } else if let Some(name) = [
        "dist",
        "build",
        ".next",
        ".pytest_cache",
        ".mypy_cache",
        ".ruff_cache",
    ]
    .into_iter()
    .find(|n| rel.starts_with(n))
    {
        Some(name)
    } else if rel.components().any(|s| s.as_os_str() == "__pycache__") {
        Some("Python bytecode")
    } else {
        None
    }
}
fn small(root: &Path, key: &str) -> Result<Option<String>> {
    let p = root.join(key);
    if safe_fs::inspect(&p)?.is_some_and(|m| m.is_file() && m.len() <= 2 * 1024 * 1024) {
        return fs::read_to_string(p).map(Some).map_err(error);
    }
    Ok(None)
}
fn prefix(path: &Path, n: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(error)?
        .take(n as u64)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    Ok(bytes)
}
fn protected_dependency(rel: &Path, dependencies: bool) -> bool {
    rel.iter().any(|n| {
        ["node_modules", ".venv", "venv", "site-packages"]
            .iter()
            .any(|v| n.eq_ignore_ascii_case(v))
    }) && !(dependencies && (rel.starts_with(".venv") || rel.starts_with("node_modules")))
}
fn evidence(root: &Path, path: &Path, dependencies: bool) -> Result<&'static str> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| Error::run("루트 이탈"))?;
    // A Python cache nested inside an installed package still belongs to the dependency.
    if protected_dependency(rel, dependencies) {
        return Err(Error::run("의존성 경계 보호"));
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let parent = rel.parent().unwrap_or(Path::new(""));
    if rel.starts_with("node_modules") {
        if !dependencies {
            return Err(Error::run("의존성 보호 (--dependencies 필요)"));
        }
        // npm local file dependencies can be installed as copies. Require a byte-for-byte
        // match to a tracked source inside the project before moving an individual file.
        let parts: Vec<_> = rel.iter().filter_map(|p| p.to_str()).collect();
        if let [
            "node_modules",
            package,
            file @ ("package.json" | "index.js"),
        ] = parts.as_slice()
            && let Some(text) = small(root, "package.json")?
            && let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(local) = manifest["dependencies"][*package]
                .as_str()
                .and_then(|s| s.strip_prefix("file:"))
            && let Ok(source) = catalog::portable_path(local)
            && !source.starts_with("node_modules")
            && source
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            && let Some(original) = small(root, &source.join(file).to_string_lossy())?
            && let Some(copy) = small(root, &rel.to_string_lossy())?
            && original == copy
        {
            let tracked = remote::command(&remote::git()?, root)
                .args(["--literal-pathspecs", "ls-files", "--error-unmatch", "--"])
                .arg(source.join(file))
                .output()
                .map_err(error)?;
            if tracked.status.success() {
                return Ok("npm file: 의존성의 추적 원본과 동일한 복사본");
            }
        }
        return Err(Error::run("의존성 원본을 확인할 수 없음"));
    }
    if rel.starts_with(".venv") && (!dependencies || small(root, ".venv/pyvenv.cfg")?.is_none()) {
        return Err(Error::run("가상환경 의존성 보호"));
    }
    if parent.file_name().is_some_and(|v| v == "__pycache__")
        && name.ends_with(".pyc")
        && let Some((module, tag)) = name.trim_end_matches(".pyc").rsplit_once(".cpython-")
        && !module.is_empty()
        && tag.len() >= 2
        && tag.bytes().all(|b| b.is_ascii_digit())
        && let Some(src) = path
            .parent()
            .and_then(Path::parent)
            .map(|p| p.join(format!("{module}.py")))
        && safe_fs::inspect(&src)?.is_some_and(|m| m.is_file())
        && let header = prefix(path, 17)?
        && header.len() == 17
        && header[2..4] == *b"\r\n"
        && header[16] & 0x7f == b'c'
    {
        return Ok("CPython 헤더와 대응하는 .py 원본 확인");
    }
    if [
        Path::new("target/debug/deps"),
        Path::new("target/release/deps"),
    ]
    .contains(&parent)
        && let Some((_, hash)) = name
            .strip_prefix("lib")
            .and_then(|s| s.strip_suffix(".rlib"))
            .and_then(|s| s.rsplit_once('-'))
        && hash.len() == 16
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && prefix(path, 8)? == b"!<arch>\n"
        && small(root, "target/CACHEDIR.TAG")?
            .is_some_and(|s| s.starts_with("Signature: 8a477f597d28d172789f06886806bc55"))
        && small(root, "Cargo.toml")?
            .and_then(|s| toml::from_str::<toml::Value>(&s).ok())
            .is_some_and(|v| {
                v.get("package")
                    .or(v.get("workspace"))
                    .is_some_and(|t| t.is_table())
            })
    {
        return Ok("Cargo 매니페스트, 캐시 서명 및 rlib 형식 확인");
    }
    Err(Error::run("재생성 근거 없음"))
}
fn boundary(cat: &Catalog, name: &str, path: &Path) -> Result<()> {
    let root = cat.path(name);
    if cat.projects[name].kind != Kind::Repo
        || !root.starts_with(&cat.root)
        || !path.starts_with(root)
        || path
            .components()
            .any(|p| safe_fs::protected_component(&p.as_os_str().to_string_lossy()))
        || cat.projects.keys().any(|n| {
            n != name && safe_fs::under(path, cat.path(n)) && !root.starts_with(cat.path(n))
        })
    {
        return Err(Error::run("프로젝트 경계 보호"));
    }
    if cat
        .projects
        .keys()
        .any(|n| n != name && safe_fs::key(root) == safe_fs::key(cat.path(n)))
    {
        return Err(Error::run("중복 등록된 프로젝트"));
    }
    safe_fs::local_path(root)?;
    let cfg = catalog::config_dir()?;
    if safe_fs::under(path, &cfg) {
        return Err(Error::run("설정 경로 보호"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fs::metadata(path).map_err(error)?.dev() != fs::metadata(root).map_err(error)?.dev() {
            return Err(Error::run("다른 파일시스템"));
        }
    }
    if !safe_fs::inspect(path)?.is_some_and(|m| m.is_file()) {
        return Err(Error::run("일반 파일 필요"));
    }
    for dir in path.ancestors().skip(1).take_while(|d| *d != root) {
        if [
            ".git",
            "HEAD",
            "Cargo.toml",
            "pyproject.toml",
            "package.json",
        ]
        .into_iter()
        .any(|n| {
            // npm install copies include a package manifest. Its source is checked separately.
            !(n == "package.json" && dir.parent() == Some(root.join("node_modules").as_path()))
                && !matches!(safe_fs::metadata(&dir.join(n)), Ok(None))
        }) {
            return Err(Error::run("중첩 저장소 보호"));
        }
    }
    Ok(())
}
fn ignored_artifacts(root: &Path, relative: &[&Path]) -> Result<HashSet<PathBuf>> {
    if !safe_fs::inspect(&root.join(".git"))?.is_some_and(|m| m.is_dir())
        || remote::repo_config(root)?.is_none()
    {
        return Err(Error::run("일반 Git 저장소가 아니거나 워크트리"));
    }
    let git = remote::git()?;
    let top = remote::command(&git, root)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(error)?;
    let top_path = std::str::from_utf8(&top.stdout)
        .map_err(|_| Error::run("Git 경로 인코딩 오류"))?
        .trim_end_matches(['\r', '\n']);
    if !top.status.success()
        || fs::canonicalize(top_path).map_err(error)? != fs::canonicalize(root).map_err(error)?
    {
        return Err(Error::run("등록 경로와 Git 루트 불일치"));
    }
    let paths = |args: &[&str]| -> Result<HashSet<PathBuf>> {
        let output = remote::command(&git, root)
            .args(args)
            .output()
            .map_err(error)?;
        if !output.status.success() {
            return Err(Error::run("Git 파일 목록 확인 실패"));
        }
        output
            .stdout
            .split(|b| *b == 0)
            .filter(|b| !b.is_empty())
            .map(|b| {
                std::str::from_utf8(b)
                    .map(PathBuf::from)
                    .map_err(|_| Error::run("Git 경로 인코딩 오류"))
            })
            .collect()
    };
    // Ask Git about the exact candidates. Listing all ignored files would walk
    // node_modules and other large trees a second time.
    let mut input = Vec::new();
    for path in relative {
        input.extend_from_slice(b"./");
        for (i, part) in path.iter().enumerate() {
            if i > 0 {
                input.push(b'/')
            }
            input.extend_from_slice(
                part.to_str()
                    .ok_or_else(|| Error::run("경로 인코딩 오류"))?
                    .as_bytes(),
            );
        }
        input.push(0);
    }
    let mut child = remote::command(&git, root)
        .args(["check-ignore", "--stdin", "-z"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(error)?;
    let mut stdin = child.stdin.take().unwrap();
    let output = std::thread::scope(|scope| -> Result<_> {
        let writer = scope.spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output().map_err(error)?;
        writer
            .join()
            .map_err(|_| Error::run("Git 입력 실패"))?
            .map_err(error)?;
        Ok(output)
    })?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(Error::run("Git ignore 확인 실패"));
    }
    let mut ignored = std::str::from_utf8(&output.stdout)
        .map_err(|_| Error::run("Git 경로 인코딩 오류"))?
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(|p| PathBuf::from(p.strip_prefix("./").unwrap_or(p)))
        .collect::<HashSet<_>>();
    for args in [
        &["ls-files", "-z"][..],
        &["ls-tree", "-r", "--name-only", "-z", "HEAD"][..],
    ] {
        let protected: HashSet<_> = paths(args)?.iter().map(|p| safe_fs::key(p)).collect();
        ignored.retain(|p| !protected.contains(&safe_fs::key(p)));
    }
    Ok(ignored)
}

struct Scan<'a> {
    cat: &'a Catalog,
    root: &'a Path,
    seen: &'a mut HashSet<Id>,
    nested: HashSet<Vec<String>>,
    deps: bool,
    blocked: Option<&'a str>,
    summaries: BTreeMap<(&'static str, &'static str), (u64, u64)>,
    row: Project,
    files: u64,
    links: u64,
    list_all_links: bool,
    progress: Option<Instant>,
}
impl Scan<'_> {
    fn warn(&mut self, path: &Path, reason: &str) {
        self.row.partial = true;
        self.row
            .skipped
            .push(format!("{}: {reason}", path.display()));
    }
    fn file(&mut self, path: &Path, id: Id, bytes: u64, nested_project: bool) {
        self.files += 1;
        if !self.seen.insert(id) {
            return;
        }
        self.row.bytes += bytes;
        let rel = path.strip_prefix(self.root).unwrap();
        let Some(class) = category(rel) else { return };
        *self.row.categories.entry(class).or_default() += bytes;
        if class == "Git metadata" {
            return;
        }
        // Most artifacts are inventory only. Do not open them or probe markers in
        // every ancestor just to conclude that no cleanup rule supports them.
        let skip = if nested_project {
            Some("중첩 프로젝트 보호")
        } else if protected_dependency(rel, self.deps) {
            Some("의존성 경계 보호")
        } else if !(rel.extension().is_some_and(|s| s == "rlib") && class == "Cargo target"
            || rel.extension().is_some_and(|s| s == "pyc")
                && rel
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|n| n == "__pycache__")
            || self.deps
                && rel.starts_with("node_modules")
                && rel.iter().count() == 3
                && rel
                    .file_name()
                    .is_some_and(|n| n == "index.js" || n == "package.json"))
        {
            Some("재생성 근거 없음")
        } else {
            None
        };
        if let Some(reason) = skip {
            let (count, total) = self.summaries.entry((class, reason)).or_default();
            *count += 1;
            *total += bytes;
            return;
        }
        let check = || -> Result<Item> {
            if let Some(reason) = self.blocked {
                return Err(Error::run(reason));
            }
            boundary(self.cat, &self.row.name, path)?;
            let reason = evidence(self.root, path, self.deps)?;
            let meta = safe_fs::metadata(path)?.ok_or_else(|| Error::run("경로 없음"))?;
            if !meta.is_file() || meta.len() != bytes || file_info(path, &meta)? != (id, 1) {
                return Err(Error::run("하드 링크 또는 변경된 파일 보호"));
            }
            Ok(Item {
                path: path.into(),
                bytes,
                reason,
                identity: id,
            })
        };
        match check() {
            Ok(item) => self.row.candidates.push(item),
            Err(e) => self
                .row
                .skipped
                .push(format!("{}: {}", path.display(), e.message)),
        }
    }
    fn walk(&mut self) -> Result<()> {
        let root = self.root;
        let m = safe_fs::inspect(root)?.ok_or_else(|| Error::run("경로 없음"))?;
        let (id, _) = file_info(root, &m)?;
        match self.cat.projects[&self.row.name].kind {
            Kind::Workspace if m.is_file() => {
                self.file(root, id, m.len(), false);
                return Ok(());
            }
            Kind::Repo if m.is_dir() => {}
            _ => return Err(Error::run("등록 종류와 경로 불일치")),
        }
        let mut dirs = 0u64;
        let mut stack = vec![(root.to_owned(), id, false)];
        // Keep only a bounded number of directory reads in flight. Consume in dispatch
        // order so disk scheduling does not decide which project/category owns a hard link.
        std::thread::scope(|scope| -> Result<()> {
            let mut workers = std::collections::VecDeque::new();
            for _ in 0..4 {
                let (send, recv) = std::sync::mpsc::sync_channel::<(PathBuf, Id, bool)>(1);
                let (reply, result) = std::sync::mpsc::sync_channel(1);
                scope.spawn(move || {
                    for (dir, expected, protected) in recv {
                        let entries = listing::directory(&dir, expected);
                        if reply.send((dir, protected, entries)).is_err() {
                            break;
                        }
                    }
                });
                workers.push_back((send, result));
            }
            let mut pending = std::collections::VecDeque::new();
            loop {
                while !stack.is_empty() && !workers.is_empty() {
                    let worker = workers.pop_front().unwrap();
                    worker
                        .0
                        .send(stack.pop().unwrap())
                        .map_err(|_| Error::run("폴더 조회 중단"))?;
                    pending.push_back(worker);
                }
                let Some(worker) = pending.pop_front() else {
                    break;
                };
                let (dir, parent_protected, entries) =
                    worker.1.recv().map_err(|_| Error::run("폴더 조회 중단"))?;
                workers.push_back(worker);
                dirs += 1;
                if let Some(last) = &mut self.progress
                    && last.elapsed() >= Duration::from_secs(2)
                {
                    eprintln!(
                        "{} 집계 중 · 폴더 {dirs}개 · 파일 {}개 · {} B",
                        self.row.name, self.files, self.row.bytes
                    );
                    *last = Instant::now();
                }
                let entries = match entries {
                    Ok(entries) => entries,
                    Err(e) => {
                        self.warn(&dir, &e.message);
                        continue;
                    }
                };
                if dir != root && entries.iter().any(|e| e.name.eq_ignore_ascii_case(".git")) {
                    self.warn(&dir, "중첩 저장소");
                    continue;
                }
                // Discover project boundaries once from the directory data already in hand.
                let npm_package = dir
                    .parent()
                    .is_some_and(|p| p.strip_prefix(root) == Ok(Path::new("node_modules")));
                let nested_project = parent_protected
                    || dir != root
                        && entries.iter().any(|e| {
                            ["HEAD", "Cargo.toml", "pyproject.toml"]
                                .iter()
                                .any(|n| e.name.eq_ignore_ascii_case(n))
                                || !npm_package && e.name.eq_ignore_ascii_case("package.json")
                        });
                for ent in entries {
                    let path = dir.join(&ent.name);
                    if !ent.name.to_str().is_some_and(safe_fs::segment_safe) {
                        self.warn(&path, "이식할 수 없는 파일 경로");
                        continue;
                    }
                    if !self.nested.is_empty() && self.nested.contains(&safe_fs::key(&path)) {
                        self.warn(&path, "다른 등록 프로젝트");
                        continue;
                    }
                    match ent.kind {
                        listing::Kind::Link => {
                            self.links += 1;
                            if self.list_all_links || self.links <= 3 {
                                self.warn(&path, "연결 경로 보호")
                            }
                        }
                        listing::Kind::Other => self.warn(&path, "특수 파일"),
                        listing::Kind::Unreadable(e) => self.warn(&path, &e),
                        _ if ent.id.0 != id.0 => self.warn(&path, "다른 파일시스템"),
                        listing::Kind::Dir => stack.push((path, ent.id, nested_project)),
                        listing::Kind::File => self.file(&path, ent.id, ent.bytes, nested_project),
                    }
                }
            }
            Ok(())
        })
    }
}
fn scan(
    cat: &Catalog,
    name: &str,
    seen: &mut HashSet<Id>,
    deps: bool,
    blocked: Option<&str>,
    list_all_links: bool,
) -> Project {
    let root = cat.path(name);
    let nested = cat
        .projects
        .keys()
        .filter(|n| n.as_str() != name && safe_fs::under(cat.path(n), root))
        .map(|n| safe_fs::key(cat.path(n)))
        .collect();
    let mut scan = Scan {
        cat,
        root,
        seen,
        nested,
        deps,
        blocked,
        summaries: BTreeMap::new(),
        row: Project {
            name: name.into(),
            path: root.into(),
            ..Default::default()
        },
        files: 0,
        links: 0,
        list_all_links,
        progress: std::io::stderr().is_terminal().then(Instant::now),
    };
    if let Err(e) = scan.walk() {
        scan.warn(root, &e.message)
    }
    let mut row = scan.row;
    if !list_all_links && scan.links > 3 {
        row.skipped.push(format!(
            "연결 경로 {}개 중 3개 표시 (전체 경로: disk --json)",
            scan.links
        ));
    }
    for ((class, reason), (count, bytes)) in scan.summaries {
        row.skipped
            .push(format!("{class}: {reason} ({count}개, {bytes} B)"))
    }
    if !row.candidates.is_empty() {
        let paths = row
            .candidates
            .iter()
            .map(|i| i.path.strip_prefix(root).unwrap())
            .collect::<Vec<_>>();
        let ignored = ignored_artifacts(root, &paths);
        row.candidates.retain(|item| {
            let reason = match &ignored {
                Ok(set) if set.contains(item.path.strip_prefix(root).unwrap()) => {
                    row.cleanable_bytes += item.bytes;
                    return true;
                }
                Ok(_) => "Git 추적 파일 또는 ignore 근거 없음",
                Err(e) => &e.message,
            };
            row.skipped
                .push(format!("{}: {reason}", item.path.display()));
            false
        });
    }
    row.candidates.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    row
}

fn quarantine(cat: &Catalog, row: &Project, deps: bool, runtime: &Path) -> Result<(usize, u64)> {
    let mut moved = (0, 0);
    let mut recovery = None;
    for item in &row.candidates {
        let check = || -> Result<()> {
            server::check_idle(runtime)?;
            boundary(cat, &row.name, &item.path)?;
            evidence(&row.path, &item.path, deps)?;
            let rel = item.path.strip_prefix(&row.path).unwrap();
            if !ignored_artifacts(&row.path, &[rel])?.contains(rel) {
                return Err(Error::run("Git 추적 파일 또는 ignore 근거 없음"));
            }
            let meta = safe_fs::inspect(&item.path)?.ok_or_else(|| Error::run("파일 없음"))?;
            if file_info(&item.path, &meta)? != (item.identity, 1) || meta.len() != item.bytes {
                return Err(Error::run("파일 크기 변경"));
            }
            Ok(())
        };
        if let Err(e) = check() {
            println!("건너뜀 {} {}", item.path.display(), e.message);
            continue;
        }
        let dir = match &recovery {
            Some(p) => p,
            None => recovery.insert(
                tempfile::Builder::new()
                    .prefix(".dev-clean-recovery-")
                    .tempdir_in(&row.path)
                    .map_err(error)?
                    .keep(),
            ),
        };
        let dest = dir.join(item.path.strip_prefix(&row.path).unwrap());
        safe_fs::directory(dest.parent().unwrap(), true)?;
        if safe_fs::inspect(&dest)?.is_some() {
            return Err(Error::run("복구 경로 충돌"));
        }
        if let Err(e) = check() {
            println!("건너뜀 {} {}", item.path.display(), e.message);
            continue;
        }
        safe_fs::inspect(&dest)?;
        safe_fs::move_new(&item.path, &dest)?;
        println!("이동 {} -> {}", item.path.display(), dest.display());
        moved.0 += 1;
        moved.1 += item.bytes;
    }
    Ok(moved)
}
pub fn run(name: Option<String>, clean: bool, apply: bool, deps: bool, json: bool) -> Result<()> {
    let dir = catalog::config_dir()?;
    safe_fs::config(&dir)?;
    if safe_fs::inspect(&dir.join(".dev-cli-transaction.json"))?.is_some() {
        return Err(Error::run("중단된 설정 저장을 먼저 복구하세요."));
    }
    let (cat, _writer) = storage::device_catalog(&dir, apply)?;
    let names = if let Some(n) = name {
        vec![cat.lookup(&n)?.0.to_owned()]
    } else {
        cat.projects.keys().cloned().collect()
    };
    let runtime = dir.join("runtime");
    let _guard = server::maintenance_lock(&runtime, apply)?;
    let blocked = server::check_idle(&runtime).err();
    let mut seen = HashSet::new();
    let mut projects = Vec::new();
    for n in names {
        let row = scan(
            &cat,
            &n,
            &mut seen,
            deps,
            blocked.as_ref().map(|e| e.message.as_str()),
            json,
        );
        projects.push(row);
    }
    projects.sort_by_key(|p| std::cmp::Reverse(p.bytes));
    let report = Report {
        total_bytes: projects.iter().map(|p| p.bytes).sum(),
        cleanable_bytes: projects.iter().map(|p| p.cleanable_bytes).sum(),
        partial: projects.iter().any(|p| p.partial),
        projects,
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| Error::run(e.to_string()))?
        );
        return Ok(());
    }
    let (mut files, mut bytes) = (0, 0);
    for p in &report.projects {
        println!(
            "{}  {} B  정리 가능 {} B  {}",
            p.name,
            p.bytes,
            p.cleanable_bytes,
            if p.partial { "부분 집계" } else { "" }
        );
        let mut classes: Vec<_> = p.categories.iter().collect();
        classes.sort_by_key(|(_, b)| std::cmp::Reverse(**b));
        for (k, v) in classes {
            println!("  {k}: {v} B");
        }
        if clean {
            for i in &p.candidates {
                println!("  {}  {} B  {}", i.path.display(), i.bytes, i.reason)
            }
        }
        for s in &p.skipped {
            println!("  건너뜀 {s}");
        }
        if apply {
            let moved = quarantine(&cat, p, deps, &runtime)?;
            files += moved.0;
            bytes += moved.1;
        } else {
            files += p.candidates.len();
            bytes += p.cleanable_bytes;
        }
    }
    println!(
        "합계 {} B  정리 가능 {} B",
        report.total_bytes, report.cleanable_bytes
    );
    if apply {
        println!("파일 {files}개 {bytes} B를 복구 폴더로 옮겼습니다.");
    } else if clean {
        println!("[dry-run] 파일 {files}개 {bytes} B를 복구 폴더로 옮깁니다.");
    }
    Ok(())
}
