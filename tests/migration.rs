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
fn two_computers_origin_export_bootstrap_and_repair() {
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
    let original = pc.config_text();
    let bundle = base.join("공유").join("projects.toml");
    let export = ["sync", "export", s(&bundle)];
    assert!(pc.run(&export, 0).contains("복제 정보 1개"));
    assert!(!bundle.parent().unwrap().exists());
    pc.run(&["sync", "export", s(&bundle), "--apply"], 0);
    let text = read(&bundle);
    assert!(
        text.contains(URL)
            && !text.contains("private comment")
            && !text.contains("장치 전용")
            && !text.contains(s(&base))
    );
    assert!(
        pc.run(
            &["sync", "export", s(bundle.parent().unwrap()), "--apply"],
            0
        )
        .contains("skipped")
    );
    assert_eq!(pc.config_text(), original);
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
    let plan = next.run(&boot, 1);
    assert!(plan.contains("planned") && plan.contains("widget"));
    assert!(!next.config.exists() && !next.root.exists());
    boot.push("--apply");
    let done = next.run(&boot, 0);
    assert!(done.contains("workspace.file"));
    let clone = next.root.join("src/widget");
    assert_eq!(read(&clone.join("data")), "working tree\n");
    assert_eq!(git(&clone, &["remote", "get-url", "origin"]).trim(), URL);
    assert!(next.run(&["list"], 0).contains("wd"));
    let cfg = next.config_text();
    fs::write(clone.join("data"), "user edits").unwrap();
    assert!(
        next.run(&["clone", "WD", "--mirror-dir", s(&mirror), "--apply"], 0)
            .contains("skipped")
    );
    assert!(next.run(&boot, 0).contains("skipped"));
    assert_eq!(read(&clone.join("data")), "user edits");
    assert_eq!(next.config_text(), cfg);

    let third = Pc::new(&base, "repair");
    third.init();
    fs::remove_dir(&third.root).unwrap();
    third.run(&["sync", "import", s(&bundle), "--apply"], 0);
    let args = [
        "doctor",
        "wd",
        "--fix",
        "--json",
        "--mirror-dir",
        s(&mirror),
    ];
    let r: Value = serde_json::from_str(&third.run(&args, 1)).unwrap();
    assert!(
        r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["status"] == "planned")
    );
    assert!(!third.root.exists());
    let mut apply = args.to_vec();
    apply.push("--apply");
    let r: Value = serde_json::from_str(&third.run(&apply, 0)).unwrap();
    assert_eq!(r["summary"]["error"], 0);
    assert!(
        r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["status"] == "applied")
    );
    let r: Value = serde_json::from_str(&third.run(&apply, 0)).unwrap();
    assert!(
        r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["status"] == "skipped")
    );
}

#[test]
fn conflict_rejection_redaction_and_incremental_import() {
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
    pc.run(&["sync", "import", s(&file), "--dry-run"], 0);
    assert_eq!(pc.config_text(), before);
    pc.run(&["sync", "import", s(&file), "--apply"], 0);
    let merged = pc.config_text();
    assert!(merged.0.starts_with(shared) && merged.0.contains(URL));
    assert_eq!(merged.1, before.1);
    pc.run(&["sync", "import", s(&file), "--apply"], 0);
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
        let msg = pc.run(&["sync", "import", s(&file), "--apply"], 2);
        assert!(!msg.contains("secret-sentinel"));
        assert_eq!(pc.config_text(), merged);
    }
    fs::write(&file, "existing bundle").unwrap();
    pc.run(&["sync", "export", s(&file), "--apply"], 1);
    assert_eq!(read(&file), "existing bundle");
    pc.run(&["sync", "export", s(&file), "--apply", "--dry-run"], 2);
    let repo = pc.root.join("bad");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    pc.set("version=1\n[projects.b]\nkind='repo'\npath='bad'\n");
    for url in [
        "https://secret-sentinel@host.example/team/r",
        "https://host.example/team/r#secret-sentinel",
        "../secret-sentinel",
        "ext::secret-sentinel",
    ] {
        git(&repo, &["config", "remote.origin.url", url]);
        let out = base.join("redacted.toml");
        let msg = pc.run(&["sync", "export", s(&out), "--apply"], 0);
        assert!(!msg.contains("secret-sentinel"));
        let body = read(&out);
        assert!(!body.contains("remote") && !body.contains("secret-sentinel"));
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
    let msg = pc.run(&["clone", "--mirror-dir", s(&mirror), "--apply"], 1);
    assert!(
        msg.contains("[failed] existing")
            && msg.contains("[failed] missing")
            && msg.contains("[skipped] manual")
    );
    assert!(!pc.root.join("new/r").exists());
    assert_eq!(read(&occupied.join("note")), "preserve");
    git(&src, &["init", "--bare", "-q"]);
    pc.run(
        &["clone", "missing", "--mirror-dir", s(&mirror), "--apply"],
        0,
    );
    assert!(pc.root.join("new/r/.git").is_dir());
    pc.run(
        &["clone", "missing", "--mirror-dir", s(&mirror), "--apply"],
        0,
    );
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
    let args = ["clone", "--mirror-dir", s(&outside), "--apply"];
    assert!(pc.run(&args, 1).contains("연결 경로"));
    pc.run(&["sync", "export", s(&link.join("file")), "--apply"], 1);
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
        pc.cmd(&["bootstrap", "--from", s(&remote), "--apply"])
            .env("DEV_CONFIG_DIR", link.join("cfg"))
            .output()
            .unwrap(),
        1,
    );
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}

#[test]
fn export_worktree_uses_only_one_local_origin() {
    let (_tmp, base) = temp();
    let pc = Pc::new(&base, "worktrees");
    pc.init();
    let main = pc.root.join("main");
    fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["commit", "--allow-empty", "-qm", "base"]);
    git(&main, &["worktree", "add", "-qb", "second", "../second"]);
    pc.set("version=1\n[projects.w]\nkind='repo'\npath='second'\n");
    let preview = base.join("planned.toml");
    let export = ["sync", "export", s(&preview)];
    assert!(pc.run(&export, 0).contains("복제 정보 0개"));
    git(&main, &["remote", "add", "origin", URL]);
    assert!(pc.run(&export, 0).contains("복제 정보 1개"));
    git(
        &main,
        &[
            "config",
            "--add",
            "remote.origin.url",
            "https://host.example/team/other.git",
        ],
    );
    assert!(pc.run(&export, 0).contains("복제 정보 0개"));
    assert!(!preview.exists());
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
    let report: Value =
        serde_json::from_str(&pc.run(&["doctor", "--fix", "--apply", "--json"], 1)).unwrap();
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
