use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    cfg: PathBuf,
    repo: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let root = base.join("개발 root");
        let cfg = base.join("설정");
        let repo = root.join("앱");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir(&cfg).unwrap();
        fs::write(
            cfg.join("local.toml"),
            format!(
                "root={}\neditor='code'\n",
                toml::Value::String(root.to_str().unwrap().to_owned())
            ),
        )
        .unwrap();
        fs::write(cfg.join("projects.toml"),"# SECRET_COMMENT\nversion=1\n[projects.app]\nkind='repo'\npath='앱'\naliases=['별칭']\n").unwrap();
        Self {
            _temp: tmp,
            root,
            cfg,
            repo,
        }
    }
    fn run(&self, args: &[&str], ok: bool) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_dev"))
            .current_dir(&self.root)
            .env("DEV_CONFIG_DIR", &self.cfg)
            .stdin(Stdio::null())
            .args(args)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.success(), ok, "{args:?}\n{text}");
        text
    }
    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.cfg.join("unused"))
            .args([
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fn file(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.repo.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        path
    }
    fn id(&self) -> String {
        self.run(&["backup", "create"], true);
        self.run(&["backup", "list"], true).trim().into()
    }
}
fn link(target: &Path, path: &Path) {
    #[cfg(windows)]
    assert!(
        Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(path)
            .arg(target)
            .output()
            .unwrap()
            .status
            .success()
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
}
#[test]
fn clean_only_moves_confirmed_ignored_artifacts() {
    let f = Fixture::new();
    f.git(&["init"]);
    f.file("Cargo.toml", "[package]\nname='app'\nversion='0.1.0'\n");
    f.file(
        "target/CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    );
    f.file(".gitignore", "/target/\n/node_modules/\n");
    f.file(
        "package.json",
        r#"{"dependencies":{"local":"file:packages/local"}}"#,
    );
    f.file("packages/local/index.js", "hello");
    let dep = f.file("node_modules/local/index.js", "hello");
    let user = f.file("node_modules/local/.env", "private");
    let kept = f.file(
        "target/debug/deps/libapp-1111111111111111.rlib",
        "!<arch>\ntracked",
    );
    let moved = f.file(
        "target/debug/deps/libapp-2222222222222222.rlib",
        "!<arch>\nignored",
    );
    f.git(&["add", "."]);
    f.git(&["add", "-f", kept.to_str().unwrap()]);
    f.git(&["commit", "-m", "fixture"]);
    let unknown = f.file("target/debug/deps/notes.txt", "memo");
    let disk: Value = serde_json::from_str(&f.run(&["disk", "별칭", "--json"], true)).unwrap();
    assert_eq!(
        disk["cleanable_bytes"],
        fs::metadata(&moved).unwrap().len(),
        "{disk}"
    );
    assert_eq!(disk["projects"][0]["name"], "app");
    assert_eq!(disk["partial"], false);
    let size = fs::metadata(&moved).unwrap().len();
    for args in [
        &["clean", "--dry-run"][..],
        &["clean", "--all", "--dry-run"],
        &["clean", "별칭", "--dry-run"],
    ] {
        let plan = f.run(args, true);
        assert!(
            plan.contains("Cargo") && plan.contains(&format!("[dry-run] 파일 1개 {size} B")),
            "{plan}"
        );
        assert!(moved.exists());
    }
    for args in [&["clean"][..], &["clean"], &["clean", "--dependencies"]] {
        let refused = f.run(args, false);
        assert!(
            refused.contains("이름") && refused.contains("--all") && refused.contains("--dry-run"),
            "{refused}"
        );
        assert!(moved.exists() && dep.exists());
    }
    assert!(!f.cfg.join("runtime").exists() && !f.cfg.join(".dev-cli.lock").exists());
    let runtime = f.cfg.join("runtime/p-617070");
    fs::create_dir_all(&runtime).unwrap();
    fs::write(runtime.join("state.json"), "invalid").unwrap();
    let blocked = f.run(&["clean", "별칭"], true);
    assert!(
        blocked.contains("서버 상태 기록")
            && blocked.contains("파일 0개 0 B를 복구 폴더로 옮겼습니다"),
        "{blocked}"
    );
    assert!(moved.exists());
    fs::remove_file(runtime.join("state.json")).unwrap();
    let done = f.run(&["clean", "별칭"], true);
    assert!(
        done.contains(&format!("파일 1개 {size} B를 복구 폴더로 옮겼습니다"))
            && !done.contains("dry-run"),
        "{done}"
    );
    assert!(!moved.exists() && kept.exists() && unknown.exists() && dep.exists());
    let dest = fs::read_dir(&f.repo)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".dev-clean-recovery-")
        })
        .unwrap();
    assert_eq!(
        fs::read(dest.join(moved.strip_prefix(&f.repo).unwrap())).unwrap(),
        b"!<arch>\nignored"
    );
    f.run(&["clean", "--all", "--dependencies"], true);
    assert!(!dep.exists() && user.exists());
    f.run(&["clean", "--all"], true);
}
#[test]
fn disk_protects_links_and_counts_hard_links_once() {
    let f = Fixture::new();
    let a = f.file("a", b"1234567");
    fs::hard_link(a, f.repo.join("b")).unwrap();
    let outside = f.root.parent().unwrap().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"xx").unwrap();
    link(&outside, &f.repo.join("link"));
    let disk: Value = serde_json::from_str(&f.run(&["disk", "--json"], true)).unwrap();
    assert_eq!(disk["total_bytes"], 7);
    assert_eq!(disk["partial"], true);
    f.run(&["clean", "--all"], true);
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"xx");
    link(&outside, &f.cfg.join("backups"));
    f.run(&["backup", "create"], false);
    assert_eq!(fs::read_dir(outside).unwrap().count(), 1);
}
#[test]
fn snapshot_preserves_existing_files_and_rejects_damage() {
    let f = Fixture::new();
    for name in ["servers.toml", "env.toml", "log.txt"] {
        fs::write(f.cfg.join(name), "SECRET_PAYLOAD").unwrap();
    }
    fs::write(f.cfg.join("workspaces.toml"), "group=['app']").unwrap();
    assert!(
        f.run(&["backup", "create", "--dry-run"], true)
            .contains("[dry-run] 저장 local.toml, projects.toml, workspaces.toml")
    );
    assert!(!f.cfg.join("backups").exists() && !f.cfg.join(".dev-cli.lock").exists());
    f.run(&["backup", "create", "--include-servers"], false);
    let id = f.id();
    assert_eq!(id.len(), 64);
    assert!(
        f.run(&["backup", "create"], true)
            .contains("같은 스냅샷 유지")
    );
    assert_eq!(f.id(), id);
    let path = f.cfg.join("backups").join(format!("{id}.json"));
    let data = fs::read_to_string(&path).unwrap();
    assert!(!data.contains("SECRET"));
    assert!(!data.contains("servers.toml"));
    f.run(&["backup", "verify", &id], true);
    let original = fs::read(f.cfg.join("projects.toml")).unwrap();
    fs::remove_file(f.cfg.join("workspaces.toml")).unwrap();
    assert!(
        f.run(&["backup", "restore", &id, "--dry-run"], true)
            .contains("[dry-run] 복원")
    );
    assert!(!f.cfg.join("workspaces.toml").exists());
    let local = fs::read(f.cfg.join("local.toml")).unwrap();
    fs::write(f.cfg.join("local.toml"), "changed").unwrap();
    assert!(!f.run(&["backup", "restore", &id], false).contains("복원"));
    assert!(!f.cfg.join("workspaces.toml").exists());
    assert_eq!(fs::read(f.cfg.join("local.toml")).unwrap(), b"changed");
    fs::write(f.cfg.join("local.toml"), local).unwrap();
    let restored = f.run(&["backup", "restore", &id], true);
    assert!(
        restored.contains("복원") && !restored.contains("dry-run"),
        "{restored}"
    );
    f.run(&["backup", "restore", &id], true);
    assert_eq!(fs::read(f.cfg.join("projects.toml")).unwrap(), original);
    assert!(f.cfg.join("workspaces.toml").exists());
    f.run(&["backup", "verify", "../env.toml"], false);
    fs::write(path, "{}").unwrap();
    f.run(&["backup", "verify", &id], false);
    f.run(&["backup", "restore", &id], false);
    fs::write(
        f.cfg.join("servers.toml"),
        "[servers.app]\nprogram='npm'\nargs=['run','dev']\n",
    )
    .unwrap();
    f.run(&["backup", "create", "--include-servers"], true);
}

#[test]
fn overlapping_catalog_missing_projects_and_outside_override() {
    let f = Fixture::new();
    let inner = f.file("nested/inside", "123456789");
    f.file("file", "12");
    let outside = f.root.parent().unwrap().join("other repo");
    fs::create_dir(&outside).unwrap();
    let p = f.cfg.join("projects.toml");
    let mut text = fs::read_to_string(&p).unwrap();
    for (name, path) in [
        ("nested", "앱/nested"),
        ("outside", "outside"),
        ("missing", "missing"),
    ] {
        text.push_str(&format!("[projects.{name}]\nkind='repo'\npath='{path}'\n"));
    }
    fs::write(p, text).unwrap();
    let local = f.cfg.join("local.toml");
    let text = fs::read_to_string(&local).unwrap();
    fs::write(
        local,
        format!(
            "{text}\n[paths]\noutside={}\n",
            toml::Value::String(outside.to_str().unwrap().into())
        ),
    )
    .unwrap();
    let foreign = outside.join("__pycache__/mod.cpython-311.pyc");
    fs::create_dir_all(foreign.parent().unwrap()).unwrap();
    fs::write(&foreign, [0; 17]).unwrap();
    let result: Value = serde_json::from_str(&f.run(&["disk", "--json"], true)).unwrap();
    assert_eq!(result["partial"], true);
    assert_eq!(result["total_bytes"], 28);
    assert_eq!(result["projects"][0]["name"], "outside");
    assert!(f.run(&["clean", "outside"], true).contains("경계 보호"));
    assert!(inner.exists() && foreign.exists());
}

#[test]
fn multi_batch_directory_sums_distinct_files_and_groups_dependency_skips() {
    let f = Fixture::new();
    let dir = f.repo.join("node_modules/한글 package");
    fs::create_dir_all(&dir).unwrap();
    for i in 0..512 {
        fs::write(dir.join(format!("모듈-{i:04}-long-name.js")), [0; 64]).unwrap();
    }
    fs::hard_link(dir.join("모듈-0000-long-name.js"), dir.join("duplicate.js")).unwrap();
    f.file("source.txt", "123");
    let disk: Value = serde_json::from_str(&f.run(&["disk", "별칭", "--json"], true)).unwrap();
    assert_eq!(disk["total_bytes"], 512 * 64 + 3);
    assert_eq!(disk["partial"], false);
    let row = &disk["projects"][0];
    assert_eq!(row["categories"]["node_modules"], 512 * 64);
    assert_eq!(row["cleanable_bytes"], 0);
    let skips = row["skipped"].as_array().unwrap();
    assert_eq!(skips.len(), 1);
    assert!(skips[0].as_str().unwrap().contains("512개"));
    assert!(
        f.run(&["clean", "별칭", "--dry-run"], true)
            .contains("512개")
    );
}

#[test]
fn nested_project_boundaries_protect_caches_without_opening_each_candidate() {
    let f = Fixture::new();
    f.file("lib/nested/Cargo.toml", "[workspace]");
    f.file("lib/nested/src/module.py", "x=1");
    f.file(
        "lib/nested/src/__pycache__/module.cpython-311.pyc",
        b"arbitrary",
    );
    let disk: Value = serde_json::from_str(&f.run(&["disk", "--json"], true)).unwrap();
    assert_eq!(disk["cleanable_bytes"], 0);
    assert_eq!(disk["partial"], false);
    assert!(
        disk["projects"][0]["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap().contains("중첩 프로젝트 보호"))
    );
}

#[test]
fn size_reflects_writes_through_a_hard_link_outside_the_project() {
    let f = Fixture::new();
    let inside = f.file("registered", b"x");
    let other = f.root.join("another name");
    fs::hard_link(inside, &other).unwrap();
    fs::write(other, [0; 8192]).unwrap();
    let disk: Value = serde_json::from_str(&f.run(&["disk", "--json"], true)).unwrap();
    assert_eq!(disk["total_bytes"], 8192);
}
