use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct Lab {
    tmp: TempDir,
    repo: PathBuf,
    bin: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let root = fs::canonicalize(tmp.path()).unwrap();
        #[cfg(windows)]
        let root = tmp.path().to_owned();
        let repo = root.join("현재 widget");
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let gh = bin.join(format!("gh{}", env::consts::EXE_SUFFIX));
        assert!(
            Command::new("rustc")
                .args([
                    "--edition",
                    "2024",
                    "tests/fixtures/integration_cli.rs",
                    "-o"
                ])
                .arg(&gh)
                .status()
                .unwrap()
                .success()
        );
        fs::copy(gh, bin.join(format!("orca{}", env::consts::EXE_SUFFIX))).unwrap();
        fs::write(
            tmp.path().join("projects.toml"),
            "version=1\n[projects.widget]\npath='현재 widget'\nkind='repo'\naliases=['wg']\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("local.toml"),
            format!("root='{}'\neditor='git'\n", root.display()),
        )
        .unwrap();
        let lab = Self { tmp, repo, bin };
        lab.git(&["init", "-b", "main", lab.repo.to_str().unwrap()]);
        lab
    }
    fn git(&self, args: &[&str]) {
        let o = Command::new("git")
            .current_dir(self.tmp.path())
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.tmp.path().join("unused"))
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    fn origin(&self, url: &str) {
        self.git(&[
            "-C",
            self.repo.to_str().unwrap(),
            "config",
            "remote.origin.url",
            url,
        ]);
    }
    fn dev(&self, args: &[&str]) -> Output {
        let mut dirs = vec![self.bin.clone()];
        dirs.extend(env::split_paths(&env::var_os("PATH").unwrap()));
        Command::new(env!("CARGO_BIN_EXE_dev"))
            .current_dir(self.tmp.path())
            .env("DEV_CONFIG_DIR", self.tmp.path())
            .env("DEV_FIXTURE", self.tmp.path())
            .env("PATH", env::join_paths(dirs).unwrap())
            .env("GH_HOST", "wrong.invalid")
            .env("GH_REPO", "wrong/repo")
            .env("ORCA_PAIRING_CODE", "private-fixture-pairing")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
    fn check(&self, args: &[&str], code: i32, status: &str) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        let o = self.dev(&args);
        let stdout = String::from_utf8(o.stdout).unwrap();
        let stderr = String::from_utf8(o.stderr).unwrap();
        assert!(!stdout.contains("secret-sentinel") && !stderr.contains("secret-sentinel"));
        assert_eq!(o.status.code(), Some(code), "{args:?} {stdout} {stderr}");
        let value: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(value["status"], status, "{value}");
        value["data"].clone()
    }
    fn reply(&self, key: &str, code: &str, out: &str, err: &str) {
        for (ext, contents) in [("code", code), ("out", out), ("err", err)] {
            fs::write(self.tmp.path().join(format!("{key}.{ext}")), contents).unwrap();
        }
    }
    fn orca(&self, key: &str, data: Value) {
        self.reply(key, "0", &json!({"ok":true,"result":data}).to_string(), "");
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.tmp.path().join("calls")).unwrap_or_default()
    }
}

#[test]
fn github_targets_errors_ci_and_offline_commands() {
    let f = Lab::new();
    f.check(&["gh", "repo", "wg"], 1, "origin_missing");
    for url in [
        "https://gitlab.com/one/two.git",
        "https://github.com.evil/one/two",
        "https://secret-sentinel@github.com/one/two",
        "https://github.com/one/two?auth=secret-sentinel",
        "git@github.com:one/two/three",
    ] {
        f.origin(url);
        f.check(&["gh", "repo", "wg"], 1, "unsupported_origin");
    }
    f.check(&["gh", "pr", "wg", "0"], 2, "invalid_arguments");
    f.check(
        &["gh", "pr", "wg", "https://secret-sentinel"],
        2,
        "invalid_arguments",
    );
    f.check(&["gh", "issues", "unknown"], 2, "unknown_project");
    for args in [
        &["list"][..],
        &["status", "wg"],
        &["dashboard", "--once"],
        &["doctor", "wg", "--json"],
    ] {
        let _ = f.dev(args);
    }
    assert!(f.calls().is_empty());
    f.reply("gh-repo-view","0",r#"{"nameWithOwner":"one/two","visibility":"PRIVATE","defaultBranchRef":{"name":"main"},"upstream":"secret-sentinel"}"#,"");
    for url in [
        "git@github.com:one/two.git",
        "ssh://git@github.com/one/two.git",
        "https://github.com/one/two",
    ] {
        f.origin(url);
        assert_eq!(
            f.check(&["github", "repo", "WG"], 0, "ok")["repository"],
            "github.com/one/two"
        );
    }
    f.reply("gh-pr-list", "0", "[]", "");
    f.check(&["gh", "prs", "wg"], 0, "empty");
    f.reply(
        "gh-issue-list",
        "0",
        r#"[{"number":5,"title":"https://secret-sentinel@github.com","body":"secret-sentinel"}]"#,
        "",
    );
    assert_eq!(
        f.check(&["gh", "issues", "widget"], 0, "ok")["issues"][0]["title"],
        "[숨김]"
    );
    f.reply("gh-pr-view","0",r#"{"number":31,"title":"example","state":"OPEN","isDraft":false,"baseRefName":"main","headRefName":"topic"}"#,"");
    assert_eq!(
        f.check(&["gh", "pr", "wg", "31"], 0, "ok")["pr"]["headRefName"],
        "topic"
    );
    for (bucket, status, exit, code) in [
        ("pass", "ci_complete", "0", 0),
        ("fail", "ci_failed", "1", 1),
        ("pending", "ci_pending", "8", 0),
    ] {
        f.reply(
            "gh-pr-checks",
            exit,
            &json!([{"name":"build","bucket":bucket,"state":"TEST"}]).to_string(),
            "",
        );
        f.check(&["gh", "checks", "wg", "31"], code, status);
    }
    f.reply(
        "gh-pr-checks",
        "1",
        "",
        "no checks reported on the main branch",
    );
    f.check(&["gh", "checks", "wg", "31"], 0, "empty");
    f.reply(
        "gh-pr-view",
        "1",
        "",
        "Could not resolve to a PullRequest with the number of 404.",
    );
    f.check(&["gh", "pr", "wg", "404"], 1, "pr_not_found");
    f.reply("gh-repo-view", "1", "", "HTTP 403 https://secret-sentinel");
    f.check(&["gh", "repo", "wg"], 1, "inaccessible");
    f.reply(
        "gh-auth-status",
        "4",
        "",
        "gh auth login https://secret-sentinel",
    );
    f.check(&["gh", "doctor"], 1, "unauthenticated");
    f.reply(
        "gh-auth-status",
        "1",
        "Failed to log in to github.com account secret-sentinel",
        "",
    );
    f.check(&["gh", "doctor"], 1, "unauthenticated");
    f.reply("gh-auth-status", "0", "secret-sentinel", "secret-sentinel");
    f.check(&["gh", "doctor"], 0, "authenticated");
    f.reply("gh-pr-list", "0", "secret-sentinel", "");
    f.check(&["gh", "prs", "wg"], 1, "invalid_response");
    let log = f.calls();
    for line in log.lines().filter(|s| !s.contains(r#""auth", "status""#)) {
        assert!(line.contains(r#""github.com/one/two""#), "{line}");
    }
    assert!(log.contains(r#""pr", "view", "31", "--repo""#));
    assert!(log.contains(r#""pr", "checks", "31", "--repo""#));
    f.reply("gh-repo-view", "sleep", "", "");
    let start = Instant::now();
    f.check(&["gh", "repo", "wg"], 1, "timeout");
    assert!(start.elapsed() < Duration::from_secs(22));
}

#[test]
fn missing_integration_clis_report_installation_status() {
    let dir = tempfile::tempdir().unwrap();
    for group in ["gh", "orca"] {
        let out = Command::new(env!("CARGO_BIN_EXE_dev"))
            .env("PATH", dir.path())
            .env("DEV_CONFIG_DIR", dir.path())
            .args([group, "doctor", "--json"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["status"], "cli_missing");
    }
}

fn registration(id: &str, path: &Path, hidden: bool) -> Value {
    json!({"id":id,"path":path,"displayName":"widget","kind":"git","hiddenAt":hidden.then_some(123),"upstream":"https://secret-sentinel"})
}

#[test]
fn orca_registration_workspace_selection_and_activation() {
    let f = Lab::new();
    let old = registration("old", &f.tmp.path().join("old/widget"), true);
    let live = registration("live", &f.repo.join("."), false);
    let repos = |items: Vec<Value>| f.orca("orca-repo-list", json!({"repos":items}));
    repos(vec![]);
    f.check(&["orca", "status", "wg"], 1, "unregistered");
    repos(vec![old.clone()]);
    f.check(&["orca", "status", "wg"], 2, "selection_required");
    assert_eq!(
        f.check(
            &["orca", "status", "wg", "--repo-id", "old"],
            0,
            "registered"
        )["hidden"],
        true
    );
    repos(vec![
        old.clone(),
        live.clone(),
        registration("second", &f.repo, false),
    ]);
    assert_eq!(
        f.check(&["orca", "status", "wg"], 2, "selection_required")["candidates"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    f.check(
        &["orca", "status", "wg", "--repo-id", "bogus"],
        2,
        "invalid_repo_id",
    );
    f.check(
        &["orca", "status", "wg", "--repo-id", "live"],
        0,
        "registered",
    );
    repos(vec![old, live]);
    f.check(&["orca", "doctor"], 0, "available");
    assert_eq!(
        f.check(&["orca", "status", "wg"], 0, "registered")["id"],
        "live"
    );
    let w = |key: &str| json!({"id":format!("live::{key}"),"repoId":"live","path":f.tmp.path().join(key),"hostId":"local","branch":"refs/heads/main","terminals":["secret-sentinel"],"comment":"secret-sentinel"});
    let list = |rows: Value, truncated: bool| {
        f.orca(
            "orca-worktree-list",
            json!({"worktrees":rows,"truncated":truncated,"hostScope":{"omittedHostIds":[]}}),
        )
    };
    list(json!([]), false);
    f.check(&["orca", "workspaces", "WG"], 0, "empty");
    list(json!([w("a"), w("b")]), true);
    f.check(&["orca", "activate", "wg", "main", "--apply"], 1, "partial");
    list(json!([w("a"), w("b")]), false);
    f.check(&["orca", "workspaces", "wg"], 0, "ok");
    f.check(
        &["orca", "activate", "wg", "main", "--apply"],
        2,
        "selection_required",
    );
    f.check(
        &["orca", "activate", "wg", "old::b", "--apply"],
        2,
        "workspace_not_found",
    );
    f.check(&["orca", "activate", "wg", "live::b"], 0, "preview");
    assert!(!f.calls().contains(r#""activate""#));
    f.orca(
        "orca-worktree-activate",
        json!({"requested":true,"detail":"secret-sentinel"}),
    );
    f.check(
        &["orca", "activate", "wg", "live::b", "--apply"],
        0,
        "requested",
    );
    let log = f.calls();
    assert!(log.contains(r#""list", "--repo", "id:live""#));
    assert!(log.contains(r#""activate", "--worktree", "id:live::b""#));
    assert!(!log.contains(r#""terminal""#));
    f.reply("orca-repo-list", "1", "secret-sentinel", "secret-sentinel");
    f.check(&["orca", "doctor"], 1, "orca_unavailable");
}
