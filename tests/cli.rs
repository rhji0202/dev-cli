use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_dev");

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    config: PathBuf,
    editor: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("한글 개발 root");
        fs::create_dir(&root).unwrap();
        let editor = temp
            .path()
            .join(format!("code{}", std::env::consts::EXE_SUFFIX));
        fs::copy(BIN, &editor).unwrap();
        let config = temp.path().join("설정 dir");
        let f = Self {
            _temp: temp,
            root,
            config,
            editor,
        };
        expect(
            f.cmd()
                .args(["init", "--root"])
                .arg(&f.root)
                .arg("--editor")
                .arg(&f.editor)
                .output()
                .unwrap(),
            0,
        );
        f
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.env("DEV_CONFIG_DIR", &self.config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join("unused-global-config"))
            .stdin(Stdio::null());
        cmd
    }
    fn run(&self, args: &[&str], code: i32) -> String {
        expect(self.cmd().args(args).output().unwrap(), code)
    }
    fn json(&self, args: &[&str], code: i32) -> Value {
        serde_json::from_str(&self.run(args, code)).unwrap()
    }
    fn shared(&self, body: &str) {
        fs::write(
            self.config.join("projects.toml"),
            format!("version = 1\n{body}"),
        )
        .unwrap();
    }
    fn local(&self, other: &str) {
        let mut local = fs::read_to_string(self.config.join("local.toml")).unwrap();
        local.push_str(other);
        fs::write(self.config.join("local.toml"), local).unwrap();
    }
    fn git(&self, path: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join("unused-global-config"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .args([
                "-c",
                "user.name=dev test",
                "-c",
                "user.email=dev@example.invalid",
                "-c",
                "core.hooksPath=unused-hooks",
            ])
            .arg("-C")
            .arg(path)
            .args(args)
            .output()
            .unwrap();
        expect(output, 0)
    }
    fn repo(&self, relative: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(&path).unwrap();
        self.git(&path, &["init", "-q"]);
        path
    }
}

fn expect(output: Output, code: i32) -> String {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

const TARGETS: &str = r#"
[projects.widget]
kind = "repo"
path = "wrong"
aliases = ["wg"]
tools = ["git"]
[projects.widget-release]
kind = "repo"
path = "릴리스"
[projects.sample]
kind = "workspace"
path = "편집 공간.code-workspace"
"#;

#[test]
fn init_preserves_existing_files_and_noninteractive_usage() {
    let f = Fixture::new();
    for name in ["local.toml", "projects.toml"] {
        fs::write(f.config.join(name), name).unwrap();
    }
    f.run(&["init", "--root", "missing"], 0);
    for name in ["local.toml", "projects.toml"] {
        assert_eq!(fs::read_to_string(f.config.join(name)).unwrap(), name);
    }
    fs::remove_file(f.config.join("projects.toml")).unwrap();
    f.run(&["init"], 0);
    assert_eq!(
        fs::read_to_string(f.config.join("local.toml")).unwrap(),
        "local.toml"
    );
    let empty = f.root.join("empty");
    expect(
        f.cmd()
            .env("DEV_CONFIG_DIR", &empty)
            .arg("init")
            .output()
            .unwrap(),
        2,
    );
    assert!(!empty.exists());
    expect(
        f.cmd()
            .env("DEV_CONFIG_DIR", empty)
            .arg("open")
            .output()
            .unwrap(),
        2,
    );
}

#[test]
fn open_alias_workspace_override_and_independence_from_git() {
    let f = Fixture::new();
    f.shared(TARGETS);
    f.local("\n[paths]\nWIDGET = '실제 폴더'\n");
    for p in ["실제 폴더", "릴리스"] {
        fs::create_dir(f.root.join(p)).unwrap();
    }
    fs::write(f.root.join("편집 공간.code-workspace"), "{}").unwrap();
    let common = fs::read(f.config.join("projects.toml")).unwrap();
    let local = fs::read(f.config.join("local.toml")).unwrap();
    let listing = f.run(&["list"], 0);
    assert!(
        listing.contains("실제 폴더") && listing.contains("workspace") && listing.contains("있음")
    );
    for (id, target) in [
        ("wg", "실제 폴더"),
        ("WIDGET-RELEASE", "릴리스"),
        ("sample", "편집 공간.code-workspace"),
    ] {
        let text = expect(
            f.cmd()
                .env("PATH", OsString::new())
                .args(["open", id, "--dry-run"])
                .output()
                .unwrap(),
            0,
        );
        assert!(text.contains(f.root.join(target).to_str().unwrap()));
    }
    let unknown = f
        .cmd()
        .args(["open", "widgt", "--dry-run"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("widget"));
    expect(unknown, 2);
    assert_eq!(fs::read(f.config.join("projects.toml")).unwrap(), common);
    assert_eq!(fs::read(f.config.join("local.toml")).unwrap(), local);
}

#[test]
fn invalid_paths_aliases_and_commands_fail_as_configuration_errors() {
    let f = Fixture::new();
    for path in [
        "../elsewhere",
        "a/../b",
        "C:/outside",
        "/absolute",
        r"\\server\share",
        "a/.. /b",
    ] {
        f.shared(&format!("[projects.t]\nkind='repo'\npath='{path}'"));
        assert_eq!(f.json(&["doctor", "--json"], 2)["summary"]["error"], 1);
    }
    for extra in [
        "aliases=['T']",
        "aliases=['한글', '한글']",
        "tools=['git status']",
        "command='echo'",
    ] {
        f.shared(&format!("[projects.t]\nkind='repo'\npath='.'\n{extra}"));
        f.run(&["list"], 2);
    }
    f.shared("[projects.example-lab]\nkind='repo'\npath='.'\n[projects.examplelab]\nkind='repo'\npath='.'\n[projects.example_lab]\nkind='repo'\npath='.'");
    for name in ["EXAMPLE-LAB", "examplelab", "example_lab"] {
        f.run(&["open", name, "--dry-run"], 0);
    }
}

fn has(report: &Value, id: &str, status: &str, project: Option<&str>) -> bool {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == id && c["status"] == status && c["project"].as_str() == project)
}

#[test]
fn doctor_checks_worktrees_missing_tools_and_filters_without_writes() {
    let f = Fixture::new();
    let repo = f.repo("주 저장소");
    f.git(&repo, &["commit", "--allow-empty", "-qm", "initial"]);
    f.git(&repo, &["worktree", "add", "-qb", "release", "../릴리스"]);
    fs::create_dir(repo.join("sub")).unwrap();
    fs::write(f.root.join("편집 공간.code-workspace"), "{}").unwrap();
    f.shared(&format!("{TARGETS}\n[projects.sub]\nkind='repo'\npath='주 저장소/sub'\n[projects.missing]\nkind='repo'\npath='no-dir'\ntools=['dev-test-missing-tool','dev-test-missing-tool']"));
    f.local("\n[paths]\nwidget='주 저장소'\n");
    let status = f.git(&repo, &["status", "--porcelain"]);
    let index = fs::read(repo.join(".git/index")).unwrap();
    let shared = fs::read(f.config.join("projects.toml")).unwrap();
    let local = fs::read(f.config.join("local.toml")).unwrap();
    let target = f.json(&["doctor", "wg", "--json"], 0);
    assert_eq!(target["schema_version"], 1);
    assert!(has(&target, "git.root", "ok", Some("widget")));
    assert!(
        target["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["project"].is_null() || c["project"] == "widget")
    );
    let all = f.json(&["doctor", "--json"], 1);
    assert!(has(&all, "git.root", "ok", Some("widget-release")));
    assert!(has(&all, "git.root", "error", Some("sub")));
    assert!(has(&all, "path", "error", Some("missing")));
    assert!(has(&all, "workspace.editor", "ok", Some("sample")));
    assert!(has(
        &all,
        "tool.dev-test-missing-tool",
        "error",
        Some("missing")
    ));
    for id in ["tool.git", "tool.dev-test-missing-tool"] {
        assert_eq!(
            all["checks"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["id"] == id)
                .count(),
            1
        );
    }
    f.run(&["open", "wg", "--dry-run"], 0);
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert_eq!(f.git(&repo, &["status", "--porcelain"]), status);
    assert_eq!(fs::read(f.config.join("projects.toml")).unwrap(), shared);
    assert_eq!(fs::read(f.config.join("local.toml")).unwrap(), local);
}

#[test]
fn missing_root_and_editor_still_check_independent_items() {
    let f = Fixture::new();
    f.shared(TARGETS);
    fs::write(
        f.config.join("local.toml"),
        format!(
            "root='{}'\neditor='dev-test-no-editor'\n[paths]\nwidget='{}'",
            f.root.join("absent").display(),
            f.root.display()
        ),
    )
    .unwrap();
    let r = f.json(&["doctor", "--json"], 1);
    assert!(has(&r, "editor", "error", None) && has(&r, "root", "error", None));
    assert!(has(&r, "path", "ok", Some("widget")));
    assert!(!has(&r, "path", "error", Some("widget-release")));
    f.run(&["open", "widget", "--dry-run"], 1);
}

fn dir_link(link: &Path, dest: &Path) {
    #[cfg(windows)]
    expect(
        Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(dest)
            .output()
            .map(|mut out| {
                out.stdout.clear();
                out
            })
            .unwrap(),
        0,
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(dest, link).unwrap();
}

#[test]
fn legacy_links_real_duplicate_wrong_and_dangling_are_read_only() {
    let f = Fixture::new();
    let repo = f.repo("정상 폴더");
    let wrong = f.repo("다른 대상");
    dir_link(&f.root.join("정션"), &repo);
    dir_link(&f.root.join("잘못된 연결"), &wrong);
    let gone = f.root.join("사라질 폴더");
    fs::create_dir(&gone).unwrap();
    dir_link(&f.root.join("끊어진 연결"), &gone);
    fs::remove_dir(&gone).unwrap();
    f.shared(
        "[projects.real]\nkind='repo'\npath='정상 폴더'\n[projects.link]\nkind='repo'\npath='정션'",
    );
    f.local("\n[legacy_paths]\nreal=['정션','잘못된 연결','끊어진 연결']\n");
    let r = f.json(&["doctor", "--json"], 0);
    assert!(has(&r, "legacy", "ok", Some("real")));
    assert_eq!(r["summary"]["warn"], 2);
    assert!(has(&r, "git.root", "ok", Some("link")));
    assert!(!gone.exists());
    assert!(fs::symlink_metadata(f.root.join("끊어진 연결")).is_ok());
}

#[test]
fn default_home_paths_and_shared_catalog_examples() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join(".config/dev");
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let dev = || {
        let mut cmd = Command::new(BIN);
        cmd.env_remove("DEV_CONFIG_DIR").env(home, temp.path());
        cmd
    };
    expect(
        dev()
            .env("DEV_CONFIG_DIR", &dir)
            .args(["init", "--root"])
            .arg(temp.path())
            .args(["--editor", "code"])
            .output()
            .unwrap(),
        0,
    );
    fs::write(
        dir.join("projects.toml"),
        include_str!("../examples/projects.toml"),
    )
    .unwrap();
    fs::write(
        dir.join("local.toml"),
        include_str!("../examples/local.macos.toml"),
    )
    .unwrap();
    let text = expect(dev().arg("list").output().unwrap(), 0);
    assert!(
        text.contains(
            temp.path()
                .join("dev/work/widget/widget")
                .to_str()
                .unwrap()
                .replace('/', std::path::MAIN_SEPARATOR_STR)
                .as_str()
        )
    );
    assert!(text.contains("sample-web"));
    #[cfg(windows)]
    {
        fs::write(
            dir.join("local.toml"),
            include_str!("../examples/local.windows.toml"),
        )
        .unwrap();
        assert!(expect(dev().arg("list").output().unwrap(), 0).contains("sandbox"));
    }
}

fn config_pair(f: &Fixture) -> (String, String) {
    (
        fs::read_to_string(f.config.join("projects.toml")).unwrap(),
        fs::read_to_string(f.config.join("local.toml")).unwrap(),
    )
}

#[test]
fn scan_distinguishes_registration_junctions_and_collisions_without_writes() {
    let f = Fixture::new();
    let repo = f.repo("work/current");
    let fresh = f.repo("deep/groups/work/one/new");
    f.repo("deep/two/new");
    f.repo("work/WG");
    f.repo("node_modules/skip");
    dir_link(&f.root.join("old"), &repo);
    dir_link(&f.root.join("new-link"), &fresh);
    dir_link(&f.root.join("loop"), &f.root);
    fs::create_dir(f.root.join(".workspaces")).unwrap();
    fs::write(
        f.root.join(".workspaces/team.code-workspace"),
        "{\"folders\": []}",
    )
    .unwrap();
    f.shared("[projects.real]\nkind='repo'\npath='wrong'\naliases=['wg']\n");
    f.local("\n[paths]\nREAL='work/current'\n[legacy_paths]\nreal=['old']\n");
    let before = config_pair(&f);
    let output = f.run(&["scan"], 0);
    for label in [
        "[기등록] real",
        "[등록 경로 중복] real",
        "[경로 중복]",
        "[새 후보] team",
        "dev add",
        "--name 'new-2'",
        "--name 'new-3'",
        "--name 'WG-2'",
    ] {
        assert!(output.contains(label), "{label}\n{output}");
    }
    assert!(!output.contains("skip"));
    assert_eq!(config_pair(&f), before);
    assert_eq!(fs::read_dir(&f.config).unwrap().count(), 2);
    let registered_link = f.root.join("old");
    f.run(
        &[
            "add",
            registered_link.to_str().unwrap(),
            "--name",
            "another",
        ],
        2,
    );
    assert_eq!(config_pair(&f), before);
}

#[test]
fn mutations_validate_retry_and_preserve_config_and_project_data() {
    let f = Fixture::new();
    let repo = f.repo("내 저장소");
    f.git(&repo, &["commit", "--allow-empty", "-qm", "initial"]);
    let head = f.git(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("keep.txt"), "보존").unwrap();
    let ws = f.root.join("team.code-workspace");
    fs::write(&ws, "{ // workspace\n \"folders\": [{\"path\":\".\",},],}").unwrap();
    let p = f.config.join("projects.toml");
    fs::write(&p, "\u{feff}# shared comment\r\nversion = 1\r\n\r\n[projects.keep] # inline\r\nkind='repo'\r\npath='keep'\r\ntools=['cargo']\r\n").unwrap();
    f.local("\n# device comment\n[legacy_paths]\nkeep=['old-keep'] # preserve\n");
    let initial = config_pair(&f);
    let add = [
        "add",
        repo.to_str().unwrap(),
        "--name",
        "팀.v2",
        "--alias",
        "MYTEAM",
    ];
    let mut dry = add.to_vec();
    dry.push("--dry-run");
    assert!(f.run(&dry, 0).contains("dry-run"));
    assert_eq!(config_pair(&f), initial);
    assert_eq!(fs::read_dir(&f.config).unwrap().count(), 2);
    f.run(&add, 0);
    let added = config_pair(&f);
    assert!(added.0.starts_with(&initial.0));
    assert_eq!(added.1, initial.1);
    f.run(&add, 2);
    let w = ws.to_str().unwrap();
    for options in [
        vec!["--alias", "mYtEAm"],
        vec!["--name", "KEEP"],
        vec!["--name", "x", "--alias", "X"],
    ] {
        let mut args = vec!["add", w];
        args.extend(options);
        f.run(&args, 2);
    }
    fs::create_dir(repo.join("sub")).unwrap();
    for wrong in [
        repo.join("sub"),
        repo.join("keep.txt"),
        f.root.join("missing"),
    ] {
        f.run(&["add", wrong.to_str().unwrap()], 1);
    }
    for bad in [
        "garbage",
        "[]",
        "{\"folders\":\"wrong\"}",
        "{\"folders\":[{}]}",
    ] {
        let invalid = f.root.join("invalid.code-workspace");
        fs::write(&invalid, bad).unwrap();
        f.run(&["add", invalid.to_str().unwrap()], 1);
    }
    assert_eq!(config_pair(&f), added);
    f.run(&["add", w], 0);
    f.local("\n[paths]\n'팀.V2'='내 저장소'\n");
    let mut local = config_pair(&f).1;
    local = local.replace("[legacy_paths]", "[legacy_paths]\n'팀.v2'=['old-team']");
    fs::write(f.config.join("local.toml"), local).unwrap();
    let before = config_pair(&f);
    f.run(&["remove", "myteam", "--dry-run"], 0);
    assert_eq!(config_pair(&f), before);
    f.run(&["remove", "myteam"], 0);
    let after = config_pair(&f);
    assert!(after.0.contains("[projects.team]"));
    assert!(after.0.contains("[projects.keep] # inline"));
    assert!(
        after.1.contains("keep=['old-keep'] # preserve") && after.1.contains("# device comment")
    );
    assert!(!after.1.contains("팀."));
    f.run(&["remove", "팀.v2"], 2);
    assert_eq!(after, config_pair(&f));
    assert_eq!(f.git(&repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read_to_string(repo.join("keep.txt")).unwrap(), "보존");
    f.run(&["remove", "team"], 0);
    assert!(ws.is_file());
    f.run(&add, 0);
}

#[test]
fn interrupted_mutation_readonly_failure_and_concurrent_writers() {
    let f = Fixture::new();
    f.shared("[projects.keep]\nkind='repo'\npath='keep'\n");
    f.local("\n[paths]\nkeep='override'\n");
    let local_path = f.config.join("local.toml");
    let before = config_pair(&f);
    let permissions = fs::metadata(&local_path).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&local_path, readonly).unwrap();
    f.run(&["remove", "keep"], 1);
    assert_eq!(config_pair(&f), before);
    fs::set_permissions(&local_path, permissions).unwrap();

    // Simulate termination after replacing local.toml but before the commit rename.
    let partial = before.1.replace("keep='override'", "");
    fs::write(&local_path, &partial).unwrap();
    let journal = f.config.join(".dev-cli-transaction.json");
    fs::write(
        &journal,
        serde_json::json!({
            "before": { "shared": before.0, "local": before.1 },
            "after": { "shared": "version=1\n", "local": partial }
        })
        .to_string(),
    )
    .unwrap();
    f.run(&["list"], 1);
    f.run(&["remove", "keep", "--dry-run"], 1);
    let interrupted = (config_pair(&f), fs::read(&journal).unwrap());
    for (args, code) in [
        (&["recover", "--dry-run"][..], 0),
        (&["recover", "--backup", "wrong"], 2),
    ] {
        f.run(args, code);
        assert_eq!((config_pair(&f), fs::read(&journal).unwrap()), interrupted);
    }
    assert!(f.run(&["recover"], 0).contains("중단된 설정 저장 복구"));
    assert_eq!(config_pair(&f), before);
    assert!(!journal.exists());
    assert!(f.run(&["recover"], 0).contains("저장이 없습니다"));
    f.run(&["remove", "keep"], 0);
    assert!(!journal.exists());
    let outside = f._temp.path().join("external.code-workspace");
    fs::write(&outside, "{}").unwrap();
    f.run(&["add", outside.to_str().unwrap()], 0);
    assert!(f.run(&["list"], 0).contains(outside.to_str().unwrap()));
    f.run(&["remove", "external"], 0);
    assert_eq!(fs::read_to_string(outside).unwrap(), "{}");

    let children: Vec<_> = (0..8)
        .map(|i| {
            let ws = f.root.join(format!("w{i}.code-workspace"));
            fs::write(&ws, "{}").unwrap();
            f.cmd()
                .arg("add")
                .arg(ws)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        expect(child.wait_with_output().unwrap(), 0);
    }
    assert_eq!(f.run(&["list"], 0).lines().count(), 9);
}

#[test]
fn linked_config_parent_cannot_read_or_modify_private_files() {
    let f = Fixture::new();
    let link = f._temp.path().join("linked-config");
    dir_link(&link, &f.config);
    fs::write(
        f.config.join("env.toml"),
        "[widget]\nVALUE='private-fixture'\n",
    )
    .unwrap();
    for args in [&["list"][..], &["env", "list", "widget"], &["recover"]] {
        let output = f
            .cmd()
            .env("DEV_CONFIG_DIR", &link)
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("private-fixture"));
    }
    assert!(!f.config.join(".dev-cli.lock").exists());
}

#[test]
fn recover_verified_backup_keeps_valid_file_and_damaged_original() {
    let f = Fixture::new();
    f.run(&["backup", "create"], 0);
    let id = f.run(&["backup", "list"], 0);
    let config = config_pair(&f);
    let secret = "broken-secret = [";
    fs::write(f.config.join("local.toml"), secret).unwrap();
    let files = || fs::read_dir(&f.config).unwrap().count();
    let count = files();
    let plan = f.run(&["recover", "--backup", id.trim(), "--dry-run"], 0);
    assert!(plan.contains("[dry-run] 복원 local.toml"), "{plan}");
    assert_eq!(config_pair(&f).1, secret);
    assert_eq!(files(), count);
    let out = f.run(&["recover", "--backup", id.trim()], 0);
    assert!(out.contains("복원 local.toml") && !out.contains(secret) && !out.contains("dry-run"));
    f.run(&["list"], 0);
    assert_eq!(config_pair(&f).0, config.0);
    assert!(
        fs::read_dir(&f.config).unwrap().flatten().any(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with(".damaged-")
            && fs::read_to_string(e.path()).unwrap() == secret)
    );
}

#[test]
fn dashboard_counts_files_renames_divergence_worktree_and_individual_errors() {
    let f = Fixture::new();
    let repo = f.repo("main");
    f.shared("[projects.repo]\npath='main'\nkind='repo'\naliases=['r']\n");
    let dashboard = || f.run(&["dashboard", "--once"], 0);
    assert!(dashboard().contains("최초 커밋 전"));
    fs::write(repo.join("old.txt"), "old").unwrap();
    fs::write(repo.join("both.txt"), "base").unwrap();
    f.git(&repo, &["add", "."]);
    f.git(&repo, &["commit", "-qm", "base"]);
    f.git(&repo, &["branch", "-M", "main"]);
    f.git(&repo, &["worktree", "add", "-qb", "other", "../linked"]);
    let worktree = f.root.join("linked");
    f.git(&worktree, &["commit", "--allow-empty", "-qm", "other"]);
    f.git(&repo, &["branch", "--set-upstream-to=other", "main"]);
    f.git(&repo, &["commit", "--allow-empty", "-qm", "local"]);
    f.git(&repo, &["mv", "old.txt", "한-이름.txt"]);
    fs::write(repo.join("both.txt"), "staged").unwrap();
    f.git(&repo, &["add", "both.txt"]);
    fs::write(repo.join("both.txt"), "dirty").unwrap();
    fs::create_dir(repo.join("untracked")).unwrap();
    for file in ["a", "b"] {
        fs::write(repo.join("untracked").join(file), file).unwrap();
    }
    let index = fs::read(repo.join(".git/index")).unwrap();
    let summary = dashboard();
    assert!(
        summary.contains("staged 2   unstaged 1   untracked 2")
            && summary.contains("ahead 1 behind 1"),
        "{summary}"
    );
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    f.run(&["add", worktree.to_str().unwrap()], 0);
    assert!(dashboard().contains("\n  other   staged 0"));
    f.git(&worktree, &["checkout", "--detach", "-q"]);
    let other = f.root.join("team.code-workspace");
    fs::write(&other, "{}").unwrap();
    f.run(&["add", other.to_str().unwrap()], 0);
    let mut shared = config_pair(&f).0;
    shared.push_str("\n[projects.absent]\nkind='repo'\npath='missing'\n");
    fs::write(f.config.join("projects.toml"), shared).unwrap();
    let all = dashboard();
    for field in [
        "\n  조회 실패",
        "\n  main   staged",
        "\n  detached HEAD @",
        "\n  VS Code 작업 공간",
    ] {
        assert!(all.contains(field), "{all}");
    }
}

#[test]
fn removed_commands_run_nothing() {
    let f = Fixture::new();
    let repo = f.repo("main");
    f.git(&repo, &["commit", "--allow-empty", "-qm", "base"]);
    f.shared("[projects.repo]\npath='main'\nkind='repo'\n");
    let state = || {
        (
            config_pair(&f),
            fs::read_dir(&f.config).unwrap().count(),
            fs::read_dir(&f.root).unwrap().count(),
            f.git(&repo, &["for-each-ref"]),
            f.git(&repo, &["status", "--porcelain=v2", "--branch"]),
        )
    };
    let before = state();
    for args in [
        &["sync"][..],
        &["sync", "export", "shared.toml", "--apply"],
        &["sync", "import", "shared.toml", "--apply"],
        &["status"],
        &["status", "repo"],
        &["git", "status", "repo"],
        &["git", "sync", "repo", "--apply"],
        &["branch", "create", "repo", "topic", "--apply"],
        &[
            "worktree", "add", "repo", "tree", "topic", "--new", "--apply",
        ],
        &["github", "doctor", "--json"],
        &["gh", "prs", "repo"],
        &["orca", "activate", "repo", "main", "--apply"],
    ] {
        let out = f.cmd().current_dir(&f.root).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(error.contains(&format!("'{}'", args[0])), "{error}");
    }
    assert_eq!(state(), before);

    let help = f.run(&["--help"], 0);
    let zsh = f.run(&["completion", "zsh"], 0);
    let powershell = f.run(&["completion", "powershell"], 0);
    for name in [
        "sync", "status", "git", "branch", "worktree", "github", "gh", "orca",
    ] {
        assert!(
            !help
                .lines()
                .any(|l| l.trim_start().starts_with(&format!("{name} "))),
            "{help}"
        );
        // `workspace status` stays, so look for functions of top-level commands only.
        assert!(
            !zsh.contains(&format!("_dev__subcmd__{name}_commands")),
            "{name}"
        );
    }
    let tree: Value =
        serde_json::from_str(powershell.lines().find(|l| l.starts_with('{')).unwrap()).unwrap();
    let mut commands: Vec<_> = tree["commands"].as_object().unwrap().keys().collect();
    commands.sort();
    assert_eq!(
        commands,
        [
            "add",
            "backup",
            "bootstrap",
            "clean",
            "clone",
            "completion",
            "config",
            "dashboard",
            "disk",
            "doctor",
            "down",
            "env",
            "help",
            "init",
            "list",
            "logs",
            "open",
            "ports",
            "ps",
            "recover",
            "remove",
            "restart",
            "scan",
            "up",
            "update",
            "workspace",
        ]
    );
}

// Scripts written for earlier versions pass --apply. It is accepted but no longer shown.
#[test]
fn apply_is_accepted_without_effect_and_hidden() {
    let f = Fixture::new();
    let state = || (config_pair(&f), fs::read_dir(&f.config).unwrap().count());
    let before = state();
    let id = "0".repeat(64);
    let commands = [
        &["clone"][..],
        &["bootstrap"],
        &["doctor", "--fix"],
        &["clean", "--all"],
        &["recover"],
        &["backup", "create"],
        &["backup", "restore", &id],
    ];
    for command in commands {
        let help = f.run(&[command, &["--help"]].concat(), 0);
        assert!(
            help.contains("--dry-run") && !help.contains("--apply"),
            "{help}"
        );
        f.run(&[command, &["--apply", "--dry-run"]].concat(), 2);
    }
    for args in [&["doctor", "--apply"][..], &["doctor", "--dry-run"]] {
        f.run(args, 2);
    }
    assert_eq!(state(), before);
    for shell in ["zsh", "powershell"] {
        assert!(
            !f.run(&["completion", shell], 0).contains("--apply"),
            "{shell}"
        );
    }
    // Everything except the snapshot that does not exist runs the same with the flag.
    for command in &commands[..6] {
        let plain = f.run(command, 0);
        assert_eq!(
            f.run(&[command, &["--apply"][..]].concat(), 0),
            plain.replace("저장 완료", "같은 스냅샷 유지")
        );
    }
    assert_eq!(fs::read_dir(f.config.join("backups")).unwrap().count(), 1);
}

// The installed launcher runs the program as app-<hash>, which users never type.
#[test]
fn usage_shows_the_command_name_instead_of_the_file_name() {
    let temp = tempfile::tempdir().unwrap();
    let copy = |source: &str, name: &str| {
        let path = temp
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        fs::copy(source, &path).unwrap();
        path
    };
    let app = copy(BIN, "app-0123");
    let launcher = copy(env!("CARGO_BIN_EXE_dev-install"), "launcher");
    for (program, args, code, usage) in [
        (&app, &["--help"][..], 0, "Usage: dev <COMMAND>"),
        (
            &app,
            &["config", "x", "set", "--help"],
            0,
            "Usage: dev config <NAME> set ",
        ),
        (&app, &["remove"], 2, "Usage: dev remove <NAME>"),
        (&launcher, &["update", "--help"], 0, "Usage: dev update "),
    ] {
        let output = Command::new(program)
            .args(args)
            .env("DEV_CONFIG_DIR", temp.path())
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(code), "{text}");
        assert!(text.contains(usage) && !text.contains("app-0123"), "{text}");
    }
}
