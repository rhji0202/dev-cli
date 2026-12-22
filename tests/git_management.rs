use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_dev");

fn checked(out: Output, code: i32) -> String {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(code), "{text}");
    text
}

struct Lab {
    _tmp: TempDir,
    base: PathBuf,
    config: PathBuf,
    repo: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        let base = tmp.path().to_owned();
        #[cfg(unix)]
        let base = tmp.path().canonicalize().unwrap();
        let config = base.join("설정");
        let repo = base.join("개발 repo");
        fs::create_dir(&repo).unwrap();
        fs::create_dir(&config).unwrap();
        let lab = Self {
            _tmp: tmp,
            base,
            config,
            repo,
        };
        fs::write(
            lab.config.join("projects.toml"),
            "version=1\n[projects.team]\nkind='repo'\npath='개발 repo'\naliases=['팀']\n",
        )
        .unwrap();
        fs::write(
            lab.config.join("local.toml"),
            format!("root='{}'\neditor='git'\n", lab.base.display()),
        )
        .unwrap();
        lab.git(&lab.repo, &["init", "-b", "main"]);
        fs::write(lab.repo.join(".gitignore"), "ignored\n").unwrap();
        fs::write(lab.repo.join("tracked"), "original").unwrap();
        lab.git(&lab.repo, &["add", "."]);
        lab.git(&lab.repo, &["commit", "-m", "seed"]);
        lab
    }

    fn cmd(&self, program: &str, dir: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(dir)
            .env("DEV_CONFIG_DIR", &self.config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.base.join("unused-config"))
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null());
        cmd
    }
    fn git(&self, dir: &Path, args: &[&str]) -> String {
        checked(
            self.cmd("git", dir)
                .args([
                    "-c",
                    "user.name=dev-test",
                    "-c",
                    "user.email=t@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap(),
            0,
        )
    }
    fn dev(&self, args: &[&str], code: i32) -> String {
        checked(self.cmd(BIN, &self.base).args(args).output().unwrap(), code)
    }
    fn seed_remote(&self) -> PathBuf {
        self.git(&self.base, &["clone", "--bare", "개발 repo", "bare"]);
        self.git(
            &self.repo,
            &[
                "remote",
                "add",
                "origin",
                self.base.join("bare").to_str().unwrap(),
            ],
        );
        self.git(&self.repo, &["fetch", "origin"]);
        self.git(
            &self.repo,
            &["branch", "--set-upstream-to=origin/main", "main"],
        );
        self.git(&self.base, &["clone", "bare", "peer"]);
        self.base.join("peer")
    }
    fn advance(&self, peer: &Path) {
        self.git(peer, &["commit", "--allow-empty", "-m", "advance"]);
        self.git(
            &self.base.join("bare"),
            &["fetch", peer.to_str().unwrap(), "main:refs/heads/main"],
        );
    }
}

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut paths = BTreeMap::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                paths.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    paths
}

#[test]
fn offline_preview_fast_forward_rerun_and_partial_failure() {
    let lab = Lab::new();
    let peer = lab.seed_remote();
    lab.advance(&peer);
    let file = lab.config.join("projects.toml");
    let mut config = fs::read_to_string(&file).unwrap();
    config.push_str("[projects.broken]\nkind='repo'\npath='absent'\n[projects.workspace]\nkind='workspace'\npath='team.code-workspace'\n");
    fs::write(file, config).unwrap();
    // Force a stat refresh to be useful, without changing tracked content.
    fs::write(lab.repo.join("tracked"), "original").unwrap();
    let index_mtime = || {
        fs::metadata(lab.repo.join(".git/index"))
            .unwrap()
            .modified()
            .unwrap()
    };
    let modified_before = index_mtime();
    let before = snapshot(&lab.repo);
    let settings = snapshot(&lab.config);
    for args in [
        &["git", "status", "팀"][..],
        &["git", "sync", "팀"],
        &["git", "sync", "팀", "--dry-run"],
        &["branch", "list", "팀"],
        &["branch", "create", "팀", "주제"],
        &["worktree", "list", "팀"],
        &[
            "worktree",
            "add",
            "팀",
            "연결 tree",
            "주제",
            "--new",
            "--dry-run",
        ],
    ] {
        lab.dev(args, 0);
    }
    assert_eq!(snapshot(&lab.repo), before);
    assert_eq!(index_mtime(), modified_before);
    assert_eq!(snapshot(&lab.config), settings);
    assert!(!lab.base.join("연결 tree").exists());
    assert!(
        lab.dev(&["git", "status"], 1)
            .contains("정상 1, 건너뜀 1, 실패 1")
    );
    let result = lab.dev(&["git", "sync", "--apply"], 1);
    for s in [
        "broken\t[실패]",
        "team\t[갱신]",
        "workspace\t[건너뜀]",
        "정상 1, 건너뜀 1, 실패 1",
    ] {
        assert!(result.contains(s), "{result}");
    }
    assert_eq!(
        lab.git(&lab.repo, &["rev-parse", "HEAD"]),
        lab.git(&peer, &["rev-parse", "HEAD"])
    );
    assert!(
        lab.dev(&["git", "sync", "팀", "--apply"], 0)
            .contains("[최신]")
    );
    fs::rename(lab.base.join("bare"), lab.base.join("offline")).unwrap();
    assert!(lab.dev(&["git", "sync", "팀"], 0).contains("미리보기"));
    assert!(
        lab.dev(&["git", "sync", "팀", "--apply"], 1)
            .contains("fetch 실패")
    );
    lab.dev(&["git", "sync", "팀", "--apply", "--dry-run"], 2);
    lab.dev(&["git", "status", "unknown"], 2);
    assert_eq!(snapshot(&lab.config), settings);
}

#[test]
fn protects_divergence_local_changes_detached_and_in_progress() {
    let lab = Lab::new();
    let sync = ["git", "sync", "team", "--apply"];
    assert!(lab.dev(&sync, 0).contains("upstream 없음"));
    let peer = lab.seed_remote();
    lab.advance(&peer);
    let tracked = lab.git(&lab.repo, &["rev-parse", "origin/main"]);
    fs::write(lab.repo.join("note"), "keep").unwrap();
    assert!(lab.dev(&sync, 0).contains("untracked 1"));
    fs::remove_file(lab.repo.join("note")).unwrap();
    fs::write(lab.repo.join("tracked"), "changed").unwrap();
    assert!(lab.dev(&sync, 0).contains("unstaged 1"));
    lab.git(&lab.repo, &["add", "tracked"]);
    assert!(lab.dev(&sync, 0).contains("staged 1"));
    lab.git(&lab.repo, &["commit", "-m", "local"]);
    let head = lab.git(&lab.repo, &["rev-parse", "HEAD"]);
    assert!(lab.dev(&sync, 0).contains("로컬 커밋"));
    assert_eq!(tracked, lab.git(&lab.repo, &["rev-parse", "origin/main"]));
    lab.git(&lab.repo, &["fetch", "origin"]);
    assert!(lab.dev(&sync, 0).contains("분기"));
    assert_eq!(head, lab.git(&lab.repo, &["rev-parse", "HEAD"]));
    fs::write(lab.repo.join(".git/MERGE_HEAD"), head.trim()).unwrap();
    assert!(lab.dev(&sync, 0).contains("merge 진행 중"));
    fs::remove_file(lab.repo.join(".git/MERGE_HEAD")).unwrap();
    lab.git(&lab.repo, &["switch", "--detach"]);
    assert!(lab.dev(&sync, 0).contains("detached HEAD"));
}

#[test]
fn detects_rewritten_upstream_after_fetch() {
    let lab = Lab::new();
    let peer = lab.seed_remote();
    let head = lab.git(&lab.repo, &["rev-parse", "HEAD"]);
    lab.git(&peer, &["switch", "--orphan", "replacement"]);
    lab.git(&peer, &["commit", "--allow-empty", "-m", "new history"]);
    lab.git(&lab.base, &["clone", "--bare", "peer", "rewritten"]);
    let rewritten = lab.base.join("rewritten");
    lab.git(
        &lab.repo,
        &["remote", "set-url", "origin", rewritten.to_str().unwrap()],
    );
    lab.git(
        &lab.repo,
        &["config", "branch.main.merge", "refs/heads/replacement"],
    );
    // Seed a stale tracking ref. The fetch discovers a different history.
    lab.git(
        &lab.repo,
        &["update-ref", "refs/remotes/origin/replacement", head.trim()],
    );
    let result = lab.dev(&["git", "sync", "팀", "--apply"], 0);
    assert!(result.contains("분기"), "{result}");
    assert_eq!(head, lab.git(&lab.repo, &["rev-parse", "HEAD"]));
}

#[test]
fn fast_forward_preserves_an_ignored_file_that_becomes_tracked() {
    let lab = Lab::new();
    let peer = lab.seed_remote();
    fs::write(peer.join(".gitignore"), "").unwrap();
    fs::write(peer.join("ignored"), "upstream version").unwrap();
    lab.git(&peer, &["add", "."]);
    lab.git(&peer, &["commit", "-m", "track previously ignored file"]);
    lab.advance(&peer);
    fs::write(lab.repo.join("ignored"), "local version").unwrap();
    let old_head = lab.git(&lab.repo, &["rev-parse", "HEAD"]);
    lab.dev(&["git", "sync", "팀", "--apply"], 1);
    assert_eq!(old_head, lab.git(&lab.repo, &["rev-parse", "HEAD"]));
    assert_eq!(
        fs::read(lab.repo.join("ignored")).unwrap(),
        b"local version"
    );
}

#[test]
fn removal_rejects_redirected_and_foreign_worktrees() {
    let lab = Lab::new();
    let wt = lab.base.join("linked");
    let link = lab.base.join("redirect");
    lab.dev(
        &[
            "worktree", "add", "팀", "linked", "local", "--new", "--apply",
        ],
        0,
    );
    #[cfg(windows)]
    checked(
        lab.cmd("cmd.exe", &lab.base)
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&wt)
            .output()
            .unwrap(),
        0,
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(&wt, &link).unwrap();
    lab.dev(&["worktree", "remove", "팀", "redirect", "--apply"], 1);
    assert!(wt.join("tracked").is_file());
    lab.dev(&["worktree", "remove", "팀", "linked.", "--apply"], 2);
    lab.dev(
        &["worktree", "remove", "팀", "linked/../linked", "--apply"],
        2,
    );

    let foreign = lab.base.join("foreign");
    lab.git(&lab.base, &["clone", "개발 repo", "foreign"]);
    let foreign_tree = lab.base.join("foreign-tree");
    lab.git(
        &foreign,
        &[
            "worktree",
            "add",
            "-b",
            "topic",
            foreign_tree.to_str().unwrap(),
        ],
    );
    lab.dev(&["worktree", "remove", "팀", "foreign-tree", "--apply"], 1);
    // A stale registration still names this directory after another checkout occupies it.
    fs::rename(&wt, lab.base.join("moved")).unwrap();
    fs::rename(&foreign_tree, &wt).unwrap();
    let original = snapshot(&wt);
    lab.dev(&["worktree", "remove", "팀", "linked", "--apply"], 1);
    assert_eq!(snapshot(&wt), original);
}

#[test]
fn branch_delete_refuses_detached_head() {
    let lab = Lab::new();
    lab.dev(&["branch", "create", "팀", "기능", "--apply"], 0);
    lab.git(&lab.repo, &["switch", "기능"]);
    lab.git(
        &lab.repo,
        &["commit", "--allow-empty", "-m", "only on 기능"],
    );
    lab.git(&lab.repo, &["switch", "--detach"]);
    let out = lab.dev(&["branch", "delete", "팀", "기능", "--apply"], 1);
    assert!(out.contains("detached HEAD"), "{out}");
    assert!(lab.dev(&["branch", "list", "팀"], 0).contains("기능"));
}

#[test]
fn branch_lifecycle_and_worktree_protection() {
    let lab = Lab::new();
    let run = |args: &[&str], code| lab.dev(args, code);
    let wt = "연결 tree";
    let path = lab.base.join(wt);
    run(&["branch", "create", "팀", "기능", "--apply"], 0);
    run(&["branch", "create", "팀", "기능", "--apply"], 1);
    run(&["branch", "switch", "팀", "기능"], 0);
    assert_eq!(
        lab.git(&lab.repo, &["branch", "--show-current"]).trim(),
        "main"
    );
    run(&["branch", "switch", "팀", "기능", "--apply"], 0);
    assert!(run(&["branch", "delete", "팀", "기능", "--apply"], 1).contains("사용 중"));
    lab.git(&lab.repo, &["commit", "--allow-empty", "-m", "private"]);
    fs::write(lab.repo.join("note"), "keep").unwrap();
    assert!(run(&["branch", "switch", "팀", "main", "--apply"], 1).contains("untracked 1"));
    fs::remove_file(lab.repo.join("note")).unwrap();
    run(&["branch", "switch", "팀", "main", "--apply"], 0);
    assert!(run(&["branch", "delete", "팀", "기능", "--apply"], 1).contains("미병합"));
    run(&["branch", "create", "팀", "@{-1}", "--apply"], 2);
    run(&["branch", "delete", "팀", "MAIN", "--apply"], 1);
    run(&["worktree", "add", "팀", wt, "기능", "--apply"], 0);
    run(&["worktree", "add", "팀", wt, "기능", "--apply"], 1);
    assert!(run(&["branch", "list", "팀"], 0).contains("연결 tree"));
    for action in ["switch", "delete"] {
        assert!(run(&["branch", action, "팀", "기능", "--apply"], 1).contains("사용 중"));
    }
    let rm = ["worktree", "remove", "팀", wt, "--apply"];
    assert!(run(&["worktree", "remove", "팀", "개발 repo", "--apply"], 1).contains("기본"));
    let incorrect = lab.base.join("other");
    fs::create_dir(&incorrect).unwrap();
    lab.git(&incorrect, &["init"]);
    run(&["worktree", "remove", "팀", "other", "--apply"], 1);
    assert!(incorrect.join(".git").is_dir());
    lab.git(&lab.repo, &["worktree", "lock", path.to_str().unwrap()]);
    assert!(run(&rm, 1).contains("잠겼"));
    lab.git(&lab.repo, &["worktree", "unlock", path.to_str().unwrap()]);
    for (name, expected) in [
        ("note", "untracked 1"),
        ("ignored", "ignored 1"),
        ("tracked", "unstaged 1"),
    ] {
        fs::write(path.join(name), "keep").unwrap();
        assert!(run(&rm, 1).contains(expected));
        assert_eq!(fs::read(path.join(name)).unwrap(), b"keep");
        if name == "tracked" {
            fs::write(path.join(name), "original").unwrap()
        } else {
            fs::remove_file(path.join(name)).unwrap()
        }
    }
    run(&rm[..4], 0);
    assert!(path.join(".git").is_file());
    run(&rm, 0);
    assert!(!path.exists());
    run(&rm, 1);
    assert!(run(&["branch", "list", "팀"], 0).contains("기능"));
    run(
        &["worktree", "add", "팀", wt, "별도", "--new", "--apply"],
        0,
    );
    run(&rm, 0);
    run(&["branch", "delete", "팀", "별도", "--dry-run"], 0);
    assert!(run(&["branch", "list", "팀"], 0).contains("별도"));
    run(&["branch", "delete", "팀", "별도", "--apply"], 0);
    assert!(!run(&["branch", "list", "팀"], 0).contains("별도"));
    for shell in ["powershell", "zsh"] {
        let script = run(&["completion", shell], 0);
        for name in ["branch", "worktree", "--new", "--apply"] {
            assert!(script.contains(name));
        }
    }
}

// Creating a branch only adds a ref, so files in progress are no reason to refuse.
#[test]
fn branch_create_keeps_files_in_progress() {
    let lab = Lab::new();
    fs::write(lab.repo.join("staged"), "staged").unwrap();
    lab.git(&lab.repo, &["add", "staged"]);
    fs::write(lab.repo.join("tracked"), "changed").unwrap();
    fs::write(lab.repo.join("note"), "untracked").unwrap();
    let state = || {
        (
            lab.git(&lab.repo, &["status", "--porcelain=v2", "--branch"]),
            lab.git(&lab.repo, &["diff", "HEAD"]),
            fs::read(lab.repo.join(".git/index")).unwrap(),
        )
    };
    let before = state();
    let create = |name: &str, code| lab.dev(&["branch", "create", "team", name, "--apply"], code);
    let branches = || lab.git(&lab.repo, &["branch", "--format=%(refname:short)"]);

    lab.dev(&["branch", "create", "team", "topic"], 0);
    assert_eq!(branches().trim(), "main");
    create("topic", 0);
    assert_eq!(
        lab.git(&lab.repo, &["rev-parse", "topic"]),
        lab.git(&lab.repo, &["rev-parse", "HEAD"])
    );
    assert_eq!(state(), before);

    // The other protections stay.
    assert!(create("topic", 1).contains("이미 존재"));
    for action in ["switch", "delete"] {
        let refused = lab.dev(&["branch", action, "team", "topic", "--apply"], 1);
        assert!(refused.contains("작업 파일 보존"), "{refused}");
    }
    let git = lab.repo.join(".git");
    fs::write(git.join("MERGE_HEAD"), "").unwrap();
    assert!(create("other", 1).contains("merge 진행 중"));
    fs::remove_file(git.join("MERGE_HEAD")).unwrap();
    fs::create_dir(git.join("rebase-merge")).unwrap();
    assert!(create("other", 1).contains("rebase 진행 중"));
    fs::remove_dir(git.join("rebase-merge")).unwrap();
    assert!(!branches().contains("other"));

    lab.git(
        &lab.repo,
        &["update-index", "--assume-unchanged", "tracked"],
    );
    create("hidden", 0);
}

// A slow checkout, such as LFS or a large repository, must not be stopped halfway.
#[test]
#[ignore = "takes over a minute"]
fn changes_outlast_the_query_time_limit() {
    let slow = |lab: &Lab| {
        lab.git(
            &lab.repo,
            &["config", "filter.slow.smudge", "sleep 62; cat"],
        );
        lab.git(&lab.repo, &["config", "filter.slow.clean", "cat"]);
    };
    let add = |lab: &Lab, dir: &Path| {
        fs::write(dir.join(".gitattributes"), "slow filter=slow\n").unwrap();
        fs::write(dir.join("slow"), "content").unwrap();
        fs::write(dir.join("tracked"), "updated").unwrap();
        lab.git(dir, &["add", "."]);
        lab.git(dir, &["commit", "-m", "slow file"]);
    };
    let checked_out = |lab: &Lab, dir: &Path| {
        assert_eq!(fs::read_to_string(dir.join("slow")).unwrap(), "content");
        assert_eq!(lab.git(dir, &["status", "--porcelain"]), "");
    };
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let lab = Lab::new();
            let peer = lab.seed_remote();
            add(&lab, &peer);
            lab.advance(&peer);
            slow(&lab);
            let result = lab.dev(&["git", "sync", "team", "--apply"], 0);
            assert!(result.contains("[갱신]"), "{result}");
            checked_out(&lab, &lab.repo);
        });
        for worktree in [false, true] {
            scope.spawn(move || {
                let lab = Lab::new();
                lab.git(&lab.repo, &["switch", "-c", "topic"]);
                add(&lab, &lab.repo);
                lab.git(&lab.repo, &["switch", "main"]);
                slow(&lab);
                if worktree {
                    lab.dev(&["worktree", "add", "team", "tree", "topic", "--apply"], 0);
                    checked_out(&lab, &lab.base.join("tree"));
                } else {
                    lab.dev(&["branch", "switch", "team", "topic", "--apply"], 0);
                    checked_out(&lab, &lab.repo);
                }
            });
        }
    });
}
