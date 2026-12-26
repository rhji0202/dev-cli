use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

const URL: &str = "https://github.com/example/widget.git";
const BIN: &str = env!("CARGO_BIN_EXE_dev");
struct Pc {
    config: PathBuf,
    root: PathBuf,
}
impl Pc {
    fn new(base: &Path, id: &str) -> Self {
        Self {
            config: base.join(format!("config-{id}")),
            root: base.join(format!("root-{id}")),
        }
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.env("DEV_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .args(args);
        cmd
    }
    fn run(&self, args: &[&str], code: i32) -> String {
        checked(self.cmd(args).output().unwrap(), code)
    }
    fn init(&self) {
        fs::create_dir_all(&self.root).unwrap();
        self.run(&["init", "--root", s(&self.root), "--editor", "git"], 0);
    }
    fn set(&self, body: &str) {
        fs::write(self.config.join("projects.toml"), body).unwrap();
    }
    fn config_text(&self) -> (String, String) {
        (
            read(&self.config.join("projects.toml")),
            read(&self.config.join("local.toml")),
        )
    }
}
fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}
fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}
fn checked(out: Output, code: i32) -> String {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(code), "{text}");
    text
}
fn git(dir: &Path, args: &[&str]) -> String {
    checked(
        Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", dir.join("unused-git-config"))
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args([
                "-c",
                "user.name=Migration",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "core.hooksPath=unused-hooks",
            ])
            .args(args)
            .output()
            .unwrap(),
        0,
    )
}
fn temp() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    let base = tmp.path().to_owned();
    #[cfg(unix)]
    let base = tmp.path().canonicalize().unwrap();
    (tmp, base)
}

#[test]
fn two_computers_bootstrap_from_shared_list_and_repair() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "one");
    pc.init();
    let work = pc.root.join("장치 전용");
    fs::create_dir(&work).unwrap();
    git(&work, &["init", "-q"]);
    fs::write(work.join("data"), "working tree\n").unwrap();
    fs::write(
        work.join("team.code-workspace"),
        r#"{"folders":[{"path":"."}]}"#,
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "seed"]);
    git(
        &work,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:example/widget.git",
        ],
    );
    pc.set("# private comment\nversion=1\n[projects.widget]\nkind='repo'\npath='src/widget'\naliases=['wd']\ntools=['git']\n[projects.team]\nkind='workspace'\npath='src/widget/team.code-workspace'\n");
    let (_, local) = pc.config_text();
    fs::write(
        pc.config.join("local.toml"),
        format!("{local}\n[paths]\nwidget='장치 전용'\n"),
    )
    .unwrap();
    let mirror = base.join("mirror");
    let src = mirror.join("github.com/example/widget.git");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    git(&work, &["clone", "--bare", "--no-hardlinks", ".", s(&src)]);
    // A shared list exported by an earlier version stays usable with bootstrap.
    let bundle = base.join("공유").join("projects.toml");
    fs::create_dir(bundle.parent().unwrap()).unwrap();
    fs::write(&bundle, format!("version = 1\n\n[projects.team]\nkind = \"workspace\"\npath = \"src/widget/team.code-workspace\"\n\n[projects.widget]\nremote = \"{URL}\"\nkind = \"repo\"\npath = \"src/widget\"\naliases = [\"wd\"]\ntools = [\"git\"]\n")).unwrap();
    let next = Pc::new(&base, "two");
    let editor = base.join(format!("code{}", std::env::consts::EXE_SUFFIX));
    fs::copy(BIN, &editor).unwrap();
    let mut boot = vec![
        "bootstrap",
        "--root",
        s(&next.root),
        "--editor",
        s(&editor),
        "--from",
        s(bundle.parent().unwrap()),
        "--mirror-dir",
        s(&mirror),
    ];
    // Preview diagnoses the current, still absent root.
    boot.push("--dry-run");
    let plan = next.run(&boot, 1);
    assert!(plan.contains("planned") && plan.contains("widget"));
    assert!(!next.config.exists() && !next.root.exists());
    boot.pop();
    let done = next.run(&boot, 0);
    assert!(done.contains("workspace.file"));
    let clone = next.root.join("src/widget");
    assert_eq!(read(&clone.join("data")), "working tree\n");
    assert_eq!(git(&clone, &["remote", "get-url", "origin"]).trim(), URL);
    assert!(next.run(&["list"], 0).contains("wd"));
    let cfg = next.config_text();
    fs::write(clone.join("data"), "user edits").unwrap();
    assert!(
        next.run(&["clone", "WD", "--mirror-dir", s(&mirror)], 0)
            .contains("skipped")
    );
    assert!(next.run(&boot, 0).contains("skipped"));
    assert_eq!(read(&clone.join("data")), "user edits");
    assert_eq!(next.config_text(), cfg);

    let third = Pc::new(&base, "repair");
    third.init();
    fs::remove_dir(&third.root).unwrap();
    third.set(&read(&bundle));
    let args = [
        "doctor",
        "wd",
        "--fix",
        "--json",
        "--mirror-dir",
        s(&mirror),
    ];
    let mut plan = args.to_vec();
    plan.push("--dry-run");
    let r: Value = serde_json::from_str(&third.run(&plan, 1)).unwrap();
    assert!(
        r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["status"] == "planned")
    );
    assert!(!third.root.exists());
    let r: Value = serde_json::from_str(&third.run(&args, 0)).unwrap();
    assert_eq!(r["summary"]["error"], 0);
    assert!(
        r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["status"] == "applied")
    );
    let r: Value = serde_json::from_str(&third.run(&args, 0)).unwrap();
    assert!(
        r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["status"] == "skipped")
    );
}

#[test]
fn registered_origins_restore_on_another_computer() {
    let (_tmp, base) = temp();
    let old = Pc::new(&base, "old");
    old.init();
    let mirror = base.join("mirror");
    let repo = |name: &str, origin: Option<&str>| {
        let path = old.root.join(name);
        fs::create_dir(&path).unwrap();
        git(&path, &["init", "-q"]);
        fs::write(path.join("data"), name).unwrap();
        git(&path, &["add", "."]);
        git(&path, &["commit", "-qm", "seed"]);
        let bare = mirror.join(format!("github.com/example/{name}.git"));
        fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git(&path, &["clone", "--bare", "--no-hardlinks", ".", s(&bare)]);
        if let Some(url) = origin {
            git(&path, &["remote", "add", "origin", url]);
        }
        path
    };
    let url = |name: &str| format!("https://github.com/example/{name}.git");
    let ssh = repo("ssh", Some("git@github.com:example/ssh.git"));
    let token = repo(
        "token",
        Some("https://user:secret-sentinel@github.com/example/token.git"),
    );
    let local = repo("local", Some("../secret-sentinel"));
    let bare = repo("bare", None);
    let legacy = repo("legacy", Some(&url("legacy")));
    git(&legacy, &["worktree", "add", "-qb", "linked", "../linked"]);
    repo("kept", Some(&url("kept")));

    let before = old.config_text();
    let preview = old.run(&["add", s(&ssh), "--dry-run"], 0);
    assert!(preview.contains(&url("ssh")), "{preview}");
    assert_eq!(old.config_text(), before);
    for (path, name) in [(&ssh, "ssh"), (&token, "token")] {
        let out = old.run(&["add", s(path)], 0);
        assert!(
            out.contains(&url(name)) && !out.contains("secret-sentinel"),
            "{out}"
        );
    }
    let servers = old.config.join("servers.toml");
    fs::write(&servers, "[servers.legacy]\nproject='ssh'\nprogram='git'\n").unwrap();
    let before = old.config_text();
    assert!(old.run(&["add", s(&legacy)], 2).contains("추가 서버"));
    assert_eq!(old.config_text(), before);
    fs::remove_file(servers).unwrap();
    for path in [&local, &bare] {
        let out = old.run(&["add", s(path)], 0);
        assert!(
            out.contains("복제 정보 없음") && !out.contains("secret-sentinel"),
            "{out}"
        );
    }

    // Projects registered by an earlier version have no address yet.
    let shared = format!(
        "{}\n[projects.legacy] # 유지\nkind='repo'\npath='legacy'\n[projects.linked]\nkind='repo'\npath='linked'\n[projects.kept]\nkind='repo'\npath='kept'\nremote='https://host.example/team/kept.git'\n",
        old.config_text().0
    );
    old.set(&shared);
    let plan = old.run(&["doctor", "--fix", "--dry-run"], 0);
    assert!(
        plan.contains(&format!(
            "[planned] legacy  복제 정보 추가 {}",
            url("legacy")
        )) && plan.contains("[skipped] local  복제 정보 없음")
            && !plan.contains("secret-sentinel"),
        "{plan}"
    );
    assert_eq!(old.config_text().0, shared);
    old.run(&["doctor", "legacy", "--fix"], 0);
    let one = old.config_text().0;
    assert_eq!(one.matches(&url("legacy")).count(), 1);
    let report: Value = serde_json::from_str(&old.run(&["doctor", "--fix", "--json"], 0)).unwrap();
    assert!(
        report["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["project"] == "linked" && a["status"] == "applied")
    );
    let filled = old.config_text().0;
    assert_eq!(filled.matches(&url("legacy")).count(), 2);
    assert!(filled.contains("[projects.legacy] # 유지"));
    assert!(
        filled.contains("https://host.example/team/kept.git") && !filled.contains(&url("kept"))
    );
    assert!(!filled.contains("secret-sentinel") && !filled.contains("user"));
    old.run(&["doctor", "--fix"], 0);
    assert_eq!(old.config_text().0, filled);

    old.run(&["remove", "kept"], 0);
    let new = Pc::new(&base, "new");
    let shared = old.config.join("projects.toml");
    let list = base.join("copied.toml");
    fs::copy(shared, &list).unwrap();
    let out = new.run(
        &[
            "bootstrap",
            "--root",
            s(&new.root),
            "--editor",
            "git",
            "--from",
            s(&list),
            "--mirror-dir",
            s(&mirror),
        ],
        1,
    );
    for name in ["ssh", "token", "legacy"] {
        let clone = new.root.join(name);
        assert_eq!(read(&clone.join("data")), name, "{out}");
        assert_eq!(
            git(&clone, &["remote", "get-url", "origin"]).trim(),
            url(name)
        );
    }
    assert_eq!(read(&new.root.join("linked/data")), "legacy");
    for name in ["local", "bare"] {
        assert!(out.contains(&format!("[skipped] {name}  복제 정보 없음")));
        assert!(!new.root.join(name).exists());
    }
}

#[test]
fn https_clone_uses_only_the_credential_settings_of_the_user() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "auth");
    pc.init();
    let source = base.join("source");
    fs::create_dir(&source).unwrap();
    git(&source, &["init", "-q"]);
    fs::write(source.join("data"), "private").unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "seed"]);
    let bin = base.join("bin");
    fs::create_dir(&bin).unwrap();
    let name = format!("git{}", std::env::consts::EXE_SUFFIX);
    assert!(
        Command::new("rustc")
            .args(["--edition", "2024", "tests/fixtures/git_clone.rs", "-o"])
            .arg(bin.join(&name))
            .status()
            .unwrap()
            .success()
    );
    let path = std::env::var_os("PATH").unwrap();
    let real = std::env::split_paths(&path)
        .map(|p| p.join(&name))
        .find(|p| p.is_file())
        .unwrap();
    fs::write(bin.join("real"), s(&real)).unwrap();
    let global = base.join("gitconfig");
    fs::write(
        &global,
        r#"[credential "https://github.com"]
    helper = "!f() { test \"$1\" = get && echo username=tester && echo password=secret-sentinel; }; f"
[credential "https://host.example"]
    username = someone
[url "https://rewritten.example/"]
    insteadOf = https://github.com/
[init]
    templateDir = template-sentinel
[core]
    hooksPath = hooks-sentinel
[http]
    followRedirects = true
    extraHeader = header-sentinel
"#,
    )
    .unwrap();
    pc.set(&format!(
        "version=1\n[projects.widget]\nkind='repo'\npath='widget'\nremote='{URL}'\n"
    ));
    let run = |args: &[&str], code| {
        let paths = std::iter::once(bin.clone()).chain(std::env::split_paths(&path));
        checked(
            pc.cmd(args)
                .env("PATH", std::env::join_paths(paths).unwrap())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", &global)
                .output()
                .unwrap(),
            code,
        )
    };
    run(&["clone", "widget", "--dry-run"], 0);
    assert!(
        !bin.join("filled").exists(),
        "preview must not authenticate"
    );

    let failed = run(&["clone", "widget"], 1);
    assert!(
        failed.contains("github.com 인증") && failed.contains(&format!("git ls-remote {URL}")),
        "{failed}"
    );
    assert!(!failed.contains("secret-sentinel"), "{failed}");
    assert!(!pc.root.join("widget").exists());
    let filled = read(&bin.join("filled"));
    assert!(
        filled.contains("username=tester") && filled.contains("password=secret-sentinel"),
        "{filled}"
    );
    let config = read(&bin.join("config"));
    assert!(config.contains("credential.https://host.example.username=someone"));
    assert!(config.contains("http.followredirects=false"), "{config}");
    for blocked in [
        "insteadof",
        "template-sentinel",
        "hooks-sentinel",
        "header-sentinel",
        "http.followredirects=true",
    ] {
        assert!(!config.contains(blocked), "{config}");
    }

    fs::write(bin.join("source"), s(&source)).unwrap();
    run(&["clone", "widget"], 0);
    let clone = pc.root.join("widget");
    assert_eq!(read(&clone.join("data")), "private");
    assert!(!read(&clone.join(".git/config")).contains("secret-sentinel"));
}

#[test]
fn conflict_rejection_and_incremental_bootstrap_merge() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "home");
    pc.init();
    let shared = "\u{feff}# retained\r\nversion=1\r\n[projects.a] # inline\r\nkind='repo'\r\npath='keep'\r\naliases=['A1']\r\n";
    pc.set(shared);
    let before = pc.config_text();
    let file = base.join("transfer.toml");
    let incoming = format!(
        "{}\r\nremote='{URL}'\r\n[projects.b]\r\nkind='repo'\r\npath='other'\r\n",
        shared.trim_start_matches('\u{feff}')
    );
    fs::write(&file, &incoming).unwrap();
    // Existing checkouts are kept, so bootstrap only merges the list.
    for dir in ["keep", "other"] {
        let repo = pc.root.join(dir);
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
    }
    pc.run(&["bootstrap", "--from", s(&file), "--dry-run"], 0);
    assert_eq!(pc.config_text(), before);
    let apply = ["bootstrap", "--from", s(&file)];
    pc.run(&apply, 0);
    let merged = pc.config_text();
    assert!(merged.0.starts_with(shared) && merged.0.contains(URL));
    assert_eq!(merged.1, before.1);
    pc.run(&apply, 0);
    assert_eq!(pc.config_text(), merged);
    for bad in [
        incoming.replace("path='keep'", "path='changed'"),
        incoming.replace("projects.b", "projects.A1"),
        incoming.replace("other", "../out"),
        incoming.replace("other", ".git/objects"),
        incoming.replace("other", "aux.txt"),
        incoming.replace(URL, "https://secret-sentinel@host.example/a/b"),
        incoming.replace(URL, "https://host.example/a/b?secret-sentinel"),
        incoming.replace(URL, "ext::secret-sentinel"),
        "version=1\nunknown='secret-sentinel'\n".into(),
    ] {
        fs::write(&file, bad).unwrap();
        let msg = pc.run(&apply, 2);
        assert!(!msg.contains("secret-sentinel"));
        assert_eq!(pc.config_text(), merged);
    }
}

#[test]
fn failed_clone_is_retryable_and_existing_paths_survive() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "pc");
    pc.init();
    pc.set(&format!("version=1\n[projects.existing]\nkind='repo'\npath='occupied'\nremote='{URL}'\n[projects.missing]\nkind='repo'\npath='new/r'\nremote='{URL}'\n[projects.manual]\nkind='repo'\npath='manual'\n"));
    let occupied = pc.root.join("occupied");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("note"), "preserve").unwrap();
    let mirror = base.join("mirror");
    let src = mirror.join("github.com/example/widget.git");
    fs::create_dir_all(&src).unwrap();
    let msg = pc.run(&["clone", "--mirror-dir", s(&mirror)], 1);
    assert!(
        msg.contains("[failed] existing")
            && msg.contains("[failed] missing")
            && msg.contains("[skipped] manual")
    );
    assert!(!pc.root.join("new/r").exists());
    assert_eq!(read(&occupied.join("note")), "preserve");
    git(&src, &["init", "--bare", "-q"]);
    pc.run(&["clone", "missing", "--mirror-dir", s(&mirror)], 0);
    assert!(pc.root.join("new/r/.git").is_dir());
    pc.run(&["clone", "missing", "--mirror-dir", s(&mirror)], 0);
    assert_eq!(fs::read_dir(pc.root.join("new")).unwrap().count(), 1);
}

#[test]
fn writes_refuse_linked_paths_and_external_overrides() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "links");
    pc.init();
    let outside = base.join("outside");
    fs::create_dir(&outside).unwrap();
    let link = pc.root.join("link");
    #[cfg(windows)]
    assert!(
        Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success()
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    pc.set(&format!(
        "version=1\n[projects.bad]\nkind='repo'\npath='link/target'\nremote='{URL}'\n"
    ));
    let args = ["clone", "--mirror-dir", s(&outside)];
    assert!(pc.run(&args, 1).contains("연결 경로"));
    let local = pc.config_text().1;
    fs::write(
        pc.config.join("local.toml"),
        format!(
            "{local}\n[paths]\nbad='{}'\n",
            outside.join("target").display()
        ),
    )
    .unwrap();
    pc.run(&args, 1);
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    let remote = base.join("bundle.toml");
    fs::write(&remote, "version=1\n").unwrap();
    checked(
        pc.cmd(&["bootstrap", "--from", s(&remote)])
            .env("DEV_CONFIG_DIR", link.join("cfg"))
            .output()
            .unwrap(),
        1,
    );
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}

#[test]
fn bootstrap_rejects_an_unusable_root_before_saving_it() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "root");
    let repo = base.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    let bad = repo.join("dev");
    for args in [
        &["bootstrap", "--root", s(&bad), "--dry-run"][..],
        &["bootstrap", "--root", s(&bad)],
    ] {
        assert!(pc.run(args, 1).contains("기존 저장소 내부"));
        assert!(!pc.config.exists() && !bad.exists());
    }
    pc.run(&["bootstrap", "--root", s(&pc.root), "--editor", "git"], 0);
    assert!(pc.root.is_dir() && pc.config_text().1.contains("root-root"));
}

#[test]
fn restore_reports_manual_tool_and_workspace_steps() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "diagnose");
    pc.init();
    pc.set("version=1\n[projects.notes]\nkind='workspace'\npath='notes.code-workspace'\ntools=['dev-missing-tool-for-migration']\n");
    let path = pc.root.join("notes.code-workspace");
    fs::write(&path, "{\"folders\":[true]}").unwrap();
    let cfg = pc.config_text();
    let report: Value = serde_json::from_str(&pc.run(&["doctor", "--fix", "--json"], 1)).unwrap();
    for id in [
        "workspace.file",
        "workspace.editor",
        "tool.dev-missing-tool-for-migration",
    ] {
        assert!(
            report["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == id && c["status"] == "error" && c["hint"].is_string())
        );
    }
    assert_eq!(pc.config_text(), cfg);
    assert_eq!(read(&path), "{\"folders\":[true]}");
}
