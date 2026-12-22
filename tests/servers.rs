use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_dev");
const FLAG: &str = "DEV_CLI_FIXTURE_TCP_PORT";

// The project starts a launcher, which starts the actual listener as its child.
#[test]
fn fixture_launcher() {
    if std::env::var_os(FLAG).is_none() {
        return;
    }
    assert!(Path::new("project marker").is_file());
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fixture_listener", "--nocapture"])
        .spawn()
        .unwrap();
    assert!(child.wait().unwrap().success());
}
#[test]
fn fixture_listener() {
    let Ok(port) = std::env::var(FLAG) else {
        return;
    };
    if let Ok(expected) = std::env::var("DEV_CLI_FIXTURE_EXPECT_SECRET") {
        println!("{expected}");
        eprintln!("{expected}");
        assert!(std::env::var("API_TOKEN").ok().as_deref() == Some(&expected));
    }
    let listener = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    if let Some(path) = std::env::var_os("DEV_CLI_FIXTURE_PORT_FILE") {
        fs::write(path, listener.local_addr().unwrap().port().to_string()).unwrap();
    }
    println!("fixture stdout");
    eprintln!("fixture stderr");
    for mut client in listener.incoming().flatten() {
        let _ = write!(client, "{}", std::process::id());
        println!("client accepted");
    }
}

// The listener leaves the server's process group, as `setsid`/`setpgid` spawners do.
#[cfg(unix)]
#[test]
fn fixture_detached_launcher() {
    use std::os::unix::process::CommandExt;
    if std::env::var_os(FLAG).is_none() {
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fixture_listener", "--nocapture"])
        .process_group(0)
        .spawn()
        .unwrap();
    assert!(child.wait().unwrap().success());
}

// Runs `dev up` from inside the caller's job, like an agent or IDE shell would.
#[cfg(windows)]
#[test]
fn fixture_job_member() {
    if std::env::var_os("DEV_CLI_FIXTURE_JOB_MEMBER").is_none() {
        return;
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let up = Command::new(BIN)
        .args(["up", "ta"])
        .stdin(Stdio::null())
        .output();
    checked(up.unwrap(), true);
}

fn set_variable(f: &Fixture, project: &str, key: &str, value: &str) {
    let mut process = f
        .cmd()
        .args(["env", "set", project, key, "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(process.stdin.take().unwrap(), "{value}").unwrap();
    let output = checked(process.wait_with_output().unwrap(), true);
    assert!(!output.contains(value));
}

#[test]
fn local_environment_and_dashboard() {
    let f = Fixture::new();
    checked(
        Command::new("git")
            .arg("-C")
            .arg(&f.project)
            .args(["init", "-b", "fixture-main"])
            .output()
            .unwrap(),
        true,
    );
    let secret = "fixture-only-secret-731";
    assert!(
        !f.run(&["env", "set", "ta", "API_TOKEN", secret], false)
            .contains(secret)
    );
    set_variable(&f, "TA", "API_TOKEN", secret);
    #[cfg(windows)]
    {
        let output = Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",
            "$acl=Get-Acl -LiteralPath $env:DEV_ACL_TEST; if (!$acl.AreAccessRulesProtected -or $acl.Access.Count -ne 2) {exit 1}; $sids=$acl.Access | ForEach-Object {$_.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value}; if ('S-1-3-4' -notin $sids -or 'S-1-5-18' -notin $sids) {exit 1}"])
            .env("DEV_ACL_TEST", f.config.join("env.toml")).output().unwrap();
        assert!(output.status.success(), "환경 파일의 보호 ACL 확인 실패");
    }
    assert!(
        f.run(&["env", "list", "test-app"], true)
            .contains("API_TOKEN=********")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(f.config.join("env.toml"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }
    for args in [
        &["up", "ta", "--dry-run"][..],
        &["config", "ta"],
        &["env", "list", "TA"],
        &["dashboard", "--once"],
        &["env", "remove", "ta", "API_TOKEN", "--dry-run"],
    ] {
        assert!(!f.run(args, true).contains(secret));
    }
    let doctor = f.cmd().args(["doctor", "ta", "--json"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&doctor.stdout).contains(secret));
    assert!(!String::from_utf8_lossy(&doctor.stderr).contains(secret));
    let first = checked(
        f.cmd()
            .args(["up", "ta"])
            .env("DEV_CLI_FIXTURE_EXPECT_SECRET", secret)
            .output()
            .unwrap(),
        true,
    );
    assert!(!first.contains(secret) && probe(f.port).is_some());
    let dashboard = f.run(&["dashboard"], true);
    assert!(
        dashboard.contains("fixture-main")
            && dashboard.contains("untracked 1")
            && dashboard.contains("running")
            && dashboard.contains(&f.port.to_string())
            && !dashboard.contains("\x1b")
    );
    let logs = f.run(&["logs", "ta"], true);
    assert!(
        logs.contains("fixture stdout")
            && logs.contains("fixture stderr")
            && logs.matches("********").count() >= 2
            && !logs.contains(secret),
        "{logs}"
    );
    let second = "fixture-only-replacement-953";
    set_variable(&f, "ta", "API_TOKEN", second);
    let restart = checked(
        f.cmd()
            .args(["restart", "ta"])
            .env("DEV_CLI_FIXTURE_EXPECT_SECRET", second)
            .output()
            .unwrap(),
        true,
    );
    assert!(!restart.contains(second));
    for item in fs::read_dir(f.config.join("runtime"))
        .unwrap()
        .flatten()
        .filter(|i| i.path().is_dir())
    {
        for file in ["state.json", "request", "server.log"] {
            let text = fs::read_to_string(item.path().join(file)).unwrap();
            assert!(!text.contains(secret) && !text.contains(second));
        }
    }
    f.run(&["down", "ta"], true);
    f.run(&["env", "remove", "ta", "API_TOKEN"], true);
    assert!(!f.run(&["env", "list", "ta"], true).contains("API_TOKEN"));
    let path = f.config.join("env.toml");
    fs::write(&path, format!("bad = ['{secret}'")).unwrap();
    assert!(!f.run(&["up", "ta", "--dry-run"], false).contains(secret));
    fs::remove_file(path).unwrap();
    let original = fs::read(f.config.join("servers.toml")).unwrap();
    f.run(
        &["config", "ta", "set", "--program", "git", "--port", "0"],
        false,
    );
    f.run(&["config", "ta", "unset", "--dry-run"], true);
    assert_eq!(original, fs::read(f.config.join("servers.toml")).unwrap());
    f.run(&["config", "ta", "unset"], true);
    assert!(f.run(&["dashboard"], true).contains("설정 필요"));
}

#[test]
fn workspace_ownership_and_rollback() {
    let f = Fixture::new();
    let catalog = f.config.join("projects.toml");
    let mut entries = fs::OpenOptions::new().append(true).open(catalog).unwrap();
    for name in ["api", "broken"] {
        writeln!(
            entries,
            "[projects.{name}]\nkind='workspace'\npath='{name}.code-workspace'"
        )
        .unwrap();
        fs::write(
            f.project
                .parent()
                .unwrap()
                .join(format!("{name}.code-workspace")),
            "{}",
        )
        .unwrap();
    }
    let other = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let exe = std::env::current_exe().unwrap();
    let configure = |name, test, port: u16| {
        checked(
            f.cmd()
                .args(["config", name, "set", "--program"])
                .arg(&exe)
                .args([
                    "--arg=--exact",
                    "--arg",
                    test,
                    "--arg=--nocapture",
                    "--cwd",
                    "한글 앱",
                    "--port",
                    &port.to_string(),
                ])
                .output()
                .unwrap(),
            true,
        );
    };
    configure("api", "fixture_launcher", f.port);
    f.run(&["workspace", "create", "team", "ta", "TA"], false);
    f.run(
        &["workspace", "create", "team", "ta", "api", "--dry-run"],
        true,
    );
    assert!(!f.config.join("workspaces.toml").exists());
    f.run(&["workspace", "create", "team", "ta", "api"], true);
    f.run(&["workspace", "up", "team", "--dry-run"], false);
    assert!(!f.config.join("runtime").exists());
    configure("api", "fixture_launcher", other);
    set_variable(&f, "api", FLAG, &other.to_string());
    f.run(&["workspace", "up", "team", "--dry-run"], true);
    assert!(!f.config.join("runtime").exists());
    f.run(&["workspace", "up", "TEAM"], true);
    let before = [probe(f.port).unwrap(), probe(other).unwrap()];
    f.run(&["workspace", "up", "team"], true);
    f.run(&["workspace", "down", "team", "--dry-run"], true);
    assert_eq!(before, [probe(f.port).unwrap(), probe(other).unwrap()]);
    let status = f.run(&["workspace", "status", "team"], true);
    assert_eq!(
        status
            .lines()
            .filter(|l| l.contains("\trunning\t") && l.ends_with("\tteam"))
            .count(),
        2
    );
    f.run(&["workspace", "delete", "team"], false);
    f.run(&["workspace", "edit", "team", "ta"], false);
    f.run(&["workspace", "restart", "team"], true);
    assert_ne!(before[0], probe(f.port).unwrap());
    assert_ne!(before[1], probe(other).unwrap());
    f.run(&["workspace", "down", "team"], true);
    assert_eq!([probe(f.port), probe(other)], [None, None]);
    f.run(&["up", "ta"], true);
    let existing = probe(f.port).unwrap();
    let free = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    configure("broken", "nonexistent_test_exits_immediately", free);
    f.run(&["workspace", "edit", "team", "ta", "api", "broken"], true);
    f.run(&["workspace", "up", "team"], false);
    assert_eq!(probe(other), None);
    assert_eq!(probe(f.port), Some(existing));
    f.run(&["workspace", "edit", "team", "ta", "api"], true);
    f.run(&["workspace", "up", "team"], true);
    f.run(&["workspace", "restart", "team"], true);
    f.run(&["workspace", "down", "team"], true);
    assert_eq!(probe(f.port), Some(existing));
    assert_eq!(probe(other), None);
    f.run(&["workspace", "delete", "team"], true);
    assert!(!f.run(&["workspace", "list"], true).contains("team"));
}

#[test]
fn named_servers_share_a_project() {
    let f = Fixture::new();
    fs::create_dir(f.project.join("api")).unwrap();
    fs::write(f.project.join("api").join("project marker"), "").unwrap();
    let other = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let exe = std::env::current_exe().unwrap();
    let configure = |name: &str, extra: &[&str], ok: bool| {
        checked(
            f.cmd()
                .args(["config", name, "set", "--program"])
                .arg(&exe)
                .args([
                    "--arg=--exact",
                    "--arg=fixture_launcher",
                    "--arg=--nocapture",
                ])
                .args(extra)
                .output()
                .unwrap(),
            ok,
        )
    };
    let port = other.to_string();
    let api = ["--project", "TA", "--cwd", "api", "--port", &port];
    configure("missing", &["--cwd", "api"], false);
    configure("web-api", &["--project", "nothing"], false);
    configure("TA", &["--project", "test-app", "--cwd", "."], true);
    configure(
        "web-api",
        &[&api[..], &["--startup-timeout", "0"]].concat(),
        false,
    );
    configure("web-api", &api, true);
    let servers = fs::read_to_string(f.config.join("servers.toml")).unwrap();
    assert!(servers.contains("[servers.web-api]") && servers.contains("project = \"test-app\""));
    assert!(
        f.run(&["config", "WEB-API"], true)
            .contains("[프로젝트 test-app]")
    );
    set_variable(&f, "web-api", FLAG, &port);
    f.run(&["workspace", "create", "both", "ta", "web-api"], true);
    f.run(&["backup", "create", "--apply"], true);
    f.run(&["workspace", "up", "both"], true);
    assert!(probe(f.port).is_some() && probe(other).is_some());
    let ps = f.run(&["ps"], true);
    assert!(
        ps.contains("test-app\trunning\t") && ps.contains("web-api\trunning\t"),
        "{ps}"
    );
    let dashboard = f.run(&["dashboard", "--once"], true);
    assert!(dashboard.contains("서버 web-api   running"), "{dashboard}");
    // The variable value is shorter than 8 bytes and the fixture output is logged.
    assert!(f.run(&["logs", "web-api"], true).contains("fixture stdout"));
    f.run(&["workspace", "down", "both"], true);
    assert_eq!([probe(f.port), probe(other)], [None, None]);

    // A server that never opens the expected port fails after its own timeout.
    let free = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
        .to_string();
    configure(
        "web-api",
        &[
            "--project",
            "ta",
            "--cwd",
            "api",
            "--port",
            &free,
            "--startup-timeout",
            "2",
        ],
        true,
    );
    let start = Instant::now();
    let failed = f.run(&["up", "web-api"], false);
    assert!(failed.contains("예상 TCP 포트"), "{failed}");
    assert!(start.elapsed() < Duration::from_secs(15));
    f.run(&["config", "web-api", "unset"], true);
    f.run(&["up", "web-api"], false);
}

// A project name means the same servers in a group as in `dev up`.
#[test]
fn group_starts_the_same_servers_as_the_project() {
    let f = Fixture::new();
    let docker = FakeDocker::new(&f);
    fs::write(
        f.project.join("package.json"),
        r#"{"scripts":{"dev":"node server.js"}}"#,
    )
    .unwrap();
    let own = fs::read_to_string(f.config.join("servers.toml")).unwrap();
    let named = own.replace(
        "[servers.test-app]",
        "[servers.web-api]\nproject='test-app'",
    );
    let db = "[servers.web-db]\nproject='test-app'\ncompose='db'\n";
    fs::write(f.config.join("servers.toml"), format!("{named}{db}")).unwrap();
    // A server that is also listed by itself starts once.
    docker.run(&f, &["workspace", "create", "grp", "ta", "web-api"], true);
    let plan = docker.run(&f, &["workspace", "up", "grp", "--dry-run"], true);
    assert!(
        plan.matches("web-api: up").count() == 1
            && plan.contains("web-db: up")
            && !plan.contains("test-app"),
        "{plan}"
    );
    assert!(docker.calls().is_empty());

    docker.run(&f, &["workspace", "up", "grp"], true);
    let first = probe(f.port).unwrap();
    assert!(docker.calls().contains("compose up -d --wait"));
    fs::write(&docker.ps, r#"{"Service":"db","State":"running"}"#).unwrap();
    let ps = docker.run(&f, &["ps"], true);
    assert!(ps.contains("test-app\trunning\t"), "{ps}");
    // The group owns the project's servers, so the project cannot leave it while they run.
    let edit = docker.run(
        &f,
        &["workspace", "edit", "grp", "web-api", "--dry-run"],
        true,
    );
    assert!(edit.contains("grp: web-api"), "{edit}");
    let removed = docker.run(&f, &["workspace", "remove", "grp"], false);
    assert!(removed.contains("web-api"), "{removed}");
    docker.run(&f, &["workspace", "restart", "grp"], true);
    assert_ne!(probe(f.port).unwrap(), first);
    // Ownership of a compose service is unknown, so the group leaves it running.
    let down = docker.run(&f, &["workspace", "down", "grp"], true);
    assert!(down.contains("web-db: compose 서비스 유지"), "{down}");
    assert!(probe(f.port).is_none() && !docker.calls().contains("compose stop"));

    // With its own server configured, the project starts that server as well.
    fs::write(f.config.join("servers.toml"), format!("{own}{db}")).unwrap();
    docker.run(&f, &["workspace", "edit", "grp", "ta"], true);
    let plan = docker.run(&f, &["workspace", "up", "grp", "--dry-run"], true);
    assert!(
        plan.contains("test-app: up") && plan.contains("web-db: up"),
        "{plan}"
    );
}

#[test]
fn project_variables_reach_its_servers() {
    let f = Fixture::new();
    let own = fs::read_to_string(f.config.join("servers.toml")).unwrap();
    let named = own.replace(
        "[servers.test-app]",
        "[servers.web-api]\nproject='test-app'",
    );
    fs::write(f.config.join("servers.toml"), named).unwrap();
    f.run(&["workspace", "create", "grp", "web-api"], true);
    let expect = |start: &[&str], stop: &[&str], value: &str| {
        checked(
            f.cmd()
                .args(start)
                .env("DEV_CLI_FIXTURE_EXPECT_SECRET", value)
                .output()
                .unwrap(),
            true,
        );
        let logs = f.run(&["logs", "web-api"], true);
        assert!(!logs.contains(value), "{logs}");
        f.run(stop, true);
    };
    set_variable(&f, "ta", "API_TOKEN", "project-value-1");
    let list = f.run(&["env", "list", "web-api"], true);
    assert!(
        list.contains("API_TOKEN=******** (프로젝트 test-app)"),
        "{list}"
    );
    expect(&["up", "ta"], &["down", "ta"], "project-value-1");
    expect(
        &["workspace", "up", "grp"],
        &["workspace", "down", "grp"],
        "project-value-1",
    );
    // A variable set on the server wins, also when only its case differs.
    f.run(&["env", "remove", "ta", "API_TOKEN"], true);
    set_variable(&f, "ta", "Api_Token", "ignored-value-1");
    set_variable(&f, "web-api", "API_TOKEN", "server-value-22");
    let list = f.run(&["env", "list", "web-api"], true);
    assert!(!list.contains("프로젝트"), "{list}");
    expect(&["up", "web-api"], &["down", "ta"], "server-value-22");
    assert!(!f.run(&["env", "list", "ta"], true).contains("web-api"));
}

#[test]
fn add_rejects_names_of_additional_servers() {
    let f = Fixture::new();
    let servers = f.config.join("servers.toml");
    let mut text = fs::read_to_string(&servers).unwrap();
    text.push_str("[servers.web-api]\nproject='test-app'\nprogram='git'\n");
    fs::write(servers, text).unwrap();
    let other = f.project.parent().unwrap().join("api.code-workspace");
    fs::write(&other, "{}").unwrap();
    let path = other.to_str().unwrap();
    for name in [
        &["--name", "WEB-api"][..],
        &["--name", "api", "--alias", "web-api"],
    ] {
        for dry in [&["--dry-run"][..], &[]] {
            let out = f.run(&[&["add", path], name, dry].concat(), false);
            assert!(
                out.contains("추가 서버") && out.contains("test-app"),
                "{out}"
            );
        }
    }
    f.run(&["config", "web-api"], true);
    f.run(&["add", path], true);
}

#[test]
fn multiline_and_marked_variables_stay_out_of_logs() {
    let f = Fixture::new();
    let set = |input: &[u8]| {
        let mut process = f
            .cmd()
            .args(["env", "set", "ta", "API_TOKEN", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        process.stdin.take().unwrap().write_all(input).unwrap();
        checked(process.wait_with_output().unwrap(), true);
        let text = fs::read_to_string(f.config.join("env.toml")).unwrap();
        toml::from_str::<toml::Table>(&text).unwrap()["test-app"]["API_TOKEN"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    // Windows PowerShell 5.1 can put one or two byte order marks before piped text.
    assert_eq!(
        set("\u{feff}\u{feff}토큰\u{feff}값\r\n".as_bytes()),
        "토큰\u{feff}값"
    );

    let lines = [
        "-----BEGIN FIXTURE-----",
        "fixture-key-line-1",
        "fixture-key-line-2",
    ];
    for newline in ["\n", "\r\n"] {
        let secret = set(lines.join(newline).as_bytes());
        assert_eq!(secret, lines.join(newline));
        checked(
            f.cmd()
                .args(["up", "ta"])
                .env("DEV_CLI_FIXTURE_EXPECT_SECRET", &secret)
                .output()
                .unwrap(),
            true,
        );
        f.run(&["down", "ta"], true);
        let logs = f.run(&["logs", "ta"], true);
        assert!(
            logs.contains("fixture stdout") && lines.iter().all(|line| !logs.contains(line)),
            "{logs}"
        );
    }
}

#[test]
fn remove_deletes_secrets_and_server_settings() {
    let f = Fixture::new();
    let docker = FakeDocker::new(&f);
    let api = f.project.parent().unwrap().join("api.code-workspace");
    fs::write(&api, "{}").unwrap();
    f.run(&["add", api.to_str().unwrap()], true);
    let own = fs::read_to_string(f.config.join("servers.toml")).unwrap();
    let named = own.replace(
        "[servers.test-app]",
        "[servers.web-api]\nproject='test-app'",
    );
    fs::write(
        f.config.join("servers.toml"),
        format!(
            "{named}[servers.web-db]\nproject='test-app'\ncompose='db'\n# 보존할 주석\n[servers.api]\nprogram='git'\ncwd='.'\n"
        ),
    )
    .unwrap();
    for name in ["ta", "web-api", "api"] {
        set_variable(&f, name, "API_TOKEN", &format!("{name}-secret-value"));
    }
    let files = ["projects.toml", "local.toml", "servers.toml", "env.toml"];
    let read = || files.map(|p| fs::read_to_string(f.config.join(p)).unwrap());
    let before = read();

    docker.run(&f, &["up", "ta"], true);
    fs::write(&docker.ps, r#"{"Service":"db","State":"running"}"#).unwrap();
    for args in [&["remove", "ta", "--dry-run"][..], &["remove", "ta"]] {
        let refused = docker.run(&f, args, false);
        assert!(
            refused.contains("web-api, web-db") && refused.contains("dev down test-app"),
            "{refused}"
        );
    }
    assert!(probe(f.port).is_some());
    // A running compose service alone also blocks the removal.
    docker.run(&f, &["down", "web-api"], true);
    assert!(docker.run(&f, &["remove", "ta"], false).contains("web-db"));
    fs::write(&docker.ps, "").unwrap();
    assert_eq!(read(), before);

    let plan = docker.run(&f, &["remove", "ta", "--dry-run"], true);
    assert_eq!(read(), before);
    let done = docker.run(&f, &["remove", "ta"], true);
    for output in [&plan, &done] {
        assert!(
            output.contains("서버 설정: web-api, web-db")
                && output.contains("환경 변수: test-app (API_TOKEN), web-api (API_TOKEN)")
                && output.contains("실행 기록과 로그: web-api")
                && !output.contains("secret-value"),
            "{output}"
        );
    }
    let [projects, _, servers, env] = read();
    assert!(!projects.contains("test-app") && projects.contains("api"));
    assert!(
        servers.contains("# 보존할 주석")
            && servers.contains("[servers.api]")
            && !servers.contains("web-"),
        "{servers}"
    );
    assert!(
        env.contains("api-secret-value") && !env.contains("ta-secret-value"),
        "{env}"
    );
    assert!(!env.contains("web-api"), "{env}");
    assert!(!docker.run(&f, &["ps"], true).contains("web-api"));

    // Registering the same name again starts clean.
    fs::write(f.config.join("projects.toml"), &before[0]).unwrap();
    assert!(f.run(&["env", "list", "ta"], true).contains("0개"));
}

// A failed catalog write must not lose the settings that were deleted before it.
#[test]
fn failed_remove_restores_settings() {
    let f = Fixture::new();
    set_variable(&f, "ta", "API_TOKEN", "fixture-secret-value");
    let files = ["projects.toml", "local.toml", "servers.toml", "env.toml"];
    let before = files.map(|p| fs::read(f.config.join(p)).unwrap());
    let catalog = f.config.join("projects.toml");
    let permissions = fs::metadata(&catalog).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&catalog, readonly).unwrap();
    f.run(&["remove", "ta"], false);
    fs::set_permissions(&catalog, permissions).unwrap();
    assert_eq!(files.map(|p| fs::read(f.config.join(p)).unwrap()), before);
    f.run(&["remove", "ta"], true);
}

fn run_in(f: &Fixture, dir: &Path, args: &[&str], ok: bool) -> String {
    checked(f.cmd().current_dir(dir).args(args).output().unwrap(), ok)
}

fn dir_link(link: &Path, dest: &Path) {
    #[cfg(windows)]
    checked(
        Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(dest)
            .output()
            .unwrap(),
        true,
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(dest, link).unwrap();
}

#[test]
fn servers_run_without_a_name_in_the_project_folder() {
    let f = Fixture::new();
    let sub = f.project.join("Sub").join("깊은 폴더");
    fs::create_dir_all(&sub).unwrap();
    let plan = run_in(&f, &sub, &["up", "--dry-run"], true);
    assert!(
        plan.contains("현재 폴더의 프로젝트: test-app") && plan.contains("test-app: up"),
        "{plan}"
    );
    run_in(&f, &f.project, &["up"], true);
    let first = probe(f.port).unwrap();
    let logs = f
        .cmd()
        .current_dir(&sub)
        .args(["logs", "--tail", "50"])
        .output()
        .unwrap();
    // The notice must not mix with piped log lines.
    assert!(String::from_utf8_lossy(&logs.stderr).contains("현재 폴더의 프로젝트: test-app"));
    let logs = String::from_utf8_lossy(&logs.stdout).into_owned();
    assert!(
        logs.contains("fixture stdout") && !logs.contains("현재 폴더"),
        "{logs}"
    );
    run_in(&f, &sub, &["restart"], true);
    assert_ne!(probe(f.port).unwrap(), first);
    // A given name still wins over the folder, and prints no notice.
    let named = run_in(&f, &sub, &["down", "ta", "--dry-run"], true);
    assert!(!named.contains("현재 폴더"), "{named}");
    assert!(run_in(&f, &sub, &["down"], true).contains("test-app: stopped"));
    assert_eq!(probe(f.port), None);
}

#[test]
fn current_folder_is_not_guessed() {
    let f = Fixture::new();
    let root = f.project.parent().unwrap().to_owned();
    let inner = f.project.join("Inner");
    fs::create_dir_all(inner.join("src")).unwrap();
    let catalog = f.config.join("projects.toml");
    let base = fs::read_to_string(&catalog).unwrap();
    let project = |name: &str, kind: &str, path: &str| {
        format!("[projects.{name}]\nkind='{kind}'\npath='{path}'\n")
    };
    let file = project("space", "workspace", "space.code-workspace");
    fs::write(root.join("space.code-workspace"), "{}").unwrap();
    fs::write(
        &catalog,
        format!("{base}{file}{}", project("inner", "repo", "한글 앱/Inner")),
    )
    .unwrap();
    let down = |dir: &Path, ok| run_in(&f, dir, &["down", "--dry-run"], ok);

    // The innermost project wins. A sibling that only shares a prefix does not match.
    assert!(down(&inner.join("src"), true).contains("프로젝트: inner "));
    assert!(down(&f.project, true).contains("프로젝트: test-app "));
    let sibling = root.join("한글 앱 2");
    fs::create_dir(&sibling).unwrap();

    // Neither an unregistered folder nor a linked worktree outside the project is guessed.
    let git = |args: &[&str]| {
        checked(
            Command::new("git")
                .arg("-C")
                .arg(&f.project)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .output()
                .unwrap(),
            true,
        )
    };
    let worktree = root.join("tree");
    git(&["init", "-b", "main"]);
    git(&["commit", "--allow-empty", "-m", "seed"]);
    git(&["worktree", "add", "-b", "topic", worktree.to_str().unwrap()]);
    for dir in [&root, &sibling, &worktree] {
        for command in ["up", "down", "restart", "logs"] {
            let refused = run_in(&f, dir, &[command], false);
            assert!(
                refused.contains("등록된 프로젝트가 아닙니다") && refused.contains("dev add"),
                "{refused}"
            );
        }
    }
    assert!(!f.config.join("runtime").exists());

    // One folder under two names is ambiguous, but a project inside it is not.
    fs::write(
        &catalog,
        format!(
            "{base}{}{}",
            project("twin", "repo", "한글 앱"),
            project("inner", "repo", "한글 앱/Inner")
        ),
    )
    .unwrap();
    for command in ["up", "down", "restart", "logs"] {
        let refused = run_in(&f, &f.project, &[command], false);
        assert!(refused.contains("test-app, twin"), "{refused}");
    }
    assert!(down(&inner, true).contains("프로젝트: inner "));
}

// The same folder can be reached and registered through different spellings and links.
#[test]
fn current_folder_matches_other_spellings_of_its_path() {
    let f = Fixture::new();
    let sub = f.project.join("Sub");
    fs::create_dir(&sub).unwrap();
    let link = f.temp.path().join("link");
    dir_link(&link, &f.project);
    let local = f.config.join("local.toml");
    let base = fs::read_to_string(&local).unwrap();
    let found = |dir: &Path| {
        let output = run_in(&f, dir, &["up", "--dry-run"], true);
        assert!(output.contains("프로젝트: test-app "), "{output}");
    };
    found(&link.join("Sub"));
    #[cfg(any(windows, target_os = "macos"))]
    found(&link.join("SUB"));
    let mut paths = vec![link.to_str().unwrap().to_owned()];
    #[cfg(windows)]
    {
        let plain = f.project.to_str().unwrap();
        paths.push(format!(r"\\?\{plain}"));
        paths.push(plain.to_uppercase());
        paths.push(plain.replace('\\', "/"));
    }
    paths.push(format!("{}/", f.project.to_str().unwrap()));
    for path in paths {
        fs::write(&local, format!("{base}\n[paths]\ntest-app='{path}'\n")).unwrap();
        found(&sub);
        found(&link);
    }
}

#[test]
fn logs_of_a_project_name_its_additional_servers() {
    let f = Fixture::new();
    let path = f.config.join("servers.toml");
    let own = fs::read_to_string(&path).unwrap();
    let named = own.replace(
        "[servers.test-app]",
        "[servers.web-api]\nproject='test-app'",
    );
    let db = "[servers.web-db]\nproject='test-app'\ncompose='db'\n";
    let lists = |output: String| {
        assert!(
            output.contains("dev logs web-api")
                && output.contains("dev logs web-db")
                && !output.contains("os error"),
            "{output}"
        );
    };
    // The own server is configured but has never run.
    fs::write(&path, format!("{own}{named}{db}")).unwrap();
    lists(f.run(&["logs", "ta"], false));
    // Its log is shown once it exists.
    f.run(&["config", "web-db", "unset"], true);
    f.run(&["config", "web-api", "unset"], true);
    f.run(&["up", "ta"], true);
    fs::write(&path, format!("{own}{named}{db}")).unwrap();
    assert!(f.run(&["logs", "ta"], true).contains("fixture stdout"));

    // Without a configured own server, its old log matters only while that server still runs.
    fs::write(&path, format!("{named}{db}")).unwrap();
    assert!(f.run(&["logs", "ta"], true).contains("fixture stdout"));
    fs::write(&path, &named).unwrap();
    f.run(&["down", "ta"], true);
    assert_eq!(probe(f.port), None);
    fs::write(&path, format!("{named}{db}")).unwrap();
    lists(f.run(&["logs", "ta"], false));
    lists(run_in(&f, &f.project, &["logs"], false));
}

#[test]
fn ps_hides_projects_without_anything_to_look_at() {
    let f = Fixture::new();
    let docker = FakeDocker::new(&f);
    let ps = |args: &[&str]| {
        let path = std::env::join_paths(
            std::iter::once(docker.bin.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let out = f
            .cmd()
            .env("PATH", path)
            .env("FAKE_DOCKER_LOG", &docker.log)
            .env("FAKE_DOCKER_PS", &docker.ps)
            .arg("ps")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (text(out.stdout), text(out.stderr))
    };
    let catalog = f.config.join("projects.toml");
    let base = fs::read_to_string(&catalog).unwrap();
    fs::write(
        &catalog,
        format!(
            "{base}[projects.app]\nkind='repo'\npath='app'\n[projects.idle]\nkind='repo'\npath='idle'\n"
        ),
    )
    .unwrap();
    let mut servers = fs::read_to_string(f.config.join("servers.toml")).unwrap();
    for name in ["db", "cache"] {
        servers.push_str(&format!(
            "[servers.app-{name}]\nproject='app'\ncompose='{name}'\n"
        ));
    }
    fs::write(f.config.join("servers.toml"), servers).unwrap();
    fs::create_dir(f.project.parent().unwrap().join("app")).unwrap();

    let header = "프로젝트\t상태\tPID\tTCP\t진단\n";
    let (table, notice) = ps(&[]);
    assert_eq!(table, header);
    assert!(
        notice.contains("3개") && notice.contains("dev ps --all"),
        "{notice}"
    );
    let (all, notice) = ps(&["--all"]);
    assert_eq!(
        all,
        format!(
            "{header}app\tstopped\t-\t-\t\n  ├ app-cache\tstopped\t-\t-\t\n  └ app-db\tstopped\t-\t-\t\nidle\tstopped\t-\t-\t\ntest-app\tstopped\t-\t-\t\n"
        )
    );
    assert!(notice.is_empty(), "{notice}");

    // One server worth a look brings the whole project, including its stopped servers.
    fs::write(&docker.ps, r#"{"Service":"db","State":"running"}"#).unwrap();
    let (table, notice) = ps(&[]);
    assert_eq!(
        table,
        format!(
            "{header}app\tpartial\t-\t-\t\n  ├ app-cache\tstopped\t-\t-\t\n  └ app-db\trunning\t-\t-\t\n"
        )
    );
    assert!(notice.contains("2개"), "{notice}");
    // A failed server counts, although its project is summarized as stopped.
    fs::write(&docker.ps, "").unwrap();
    let own = fs::read_to_string(f.config.join("servers.toml")).unwrap();
    f.configure("nonexistent_test_exits_immediately", f.port);
    let failing = fs::read_to_string(f.config.join("servers.toml"))
        .unwrap()
        .replace("[servers.test-app]", "[servers.web]\nproject='test-app'");
    fs::write(
        f.config.join("servers.toml"),
        format!("{failing}[servers.web-db]\nproject='test-app'\ncompose='db'\n"),
    )
    .unwrap();
    f.run(&["up", "web"], false);
    let (table, _) = ps(&[]);
    assert!(
        table.contains("test-app\tstopped\t")
            && table.contains("├ web\tfailed\t")
            && table.contains("└ web-db\tstopped\t")
            && !table.contains("idle"),
        "{table}"
    );
    fs::write(f.config.join("servers.toml"), own).unwrap();
}

#[test]
fn log_is_replaced_while_the_server_runs() {
    const LIMIT: u64 = 10 * 1024 * 1024;
    let f = Fixture::new();
    f.run(&["up", "ta"], true);
    f.run(&["down", "ta"], true);
    let record = fs::read_dir(f.config.join("runtime"))
        .unwrap()
        .flatten()
        .find(|e| e.path().is_dir())
        .unwrap()
        .path();
    let [previous, current] = ["server.log.1", "server.log"].map(|n| record.join(n));
    // Almost full, without writing that much.
    let file = fs::OpenOptions::new().write(true).open(&current).unwrap();
    file.set_len(LIMIT - 400).unwrap();
    drop(file);
    let mut file = fs::OpenOptions::new().append(true).open(&current).unwrap();
    file.write_all(b"\nlast line of the first run").unwrap();
    drop(file);

    f.run(&["up", "ta"], true);
    let start = Instant::now();
    loop {
        let logs = f.run(&["logs", "ta", "--tail", "20"], true);
        let (before, run) = logs.rsplit_once("\n===== ").unwrap();
        assert!(before.ends_with("last line of the first run"));
        assert!(run.lines().next().unwrap().ends_with(" 시작 ====="));
        if run.contains("fixture stdout") && run.contains("fixture stderr") {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(50));
    }
    let follow = f
        .cmd()
        .args(["logs", "ta", "--tail", "0", "--follow"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(500));
    let pid = probe(f.port).unwrap();
    for _ in 1..60 {
        assert_eq!(probe(f.port), Some(pid));
    }
    let start = Instant::now();
    let accepted = "client accepted\n";
    while f.run(&["logs", "ta", "--tail", "60"], true) != accepted.repeat(60) {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(50));
    }
    assert!(fs::metadata(&previous).unwrap().len() <= LIMIT);
    assert!(fs::metadata(&current).unwrap().len() < 2000);
    assert!(f.run(&["ps"], true).contains("test-app\trunning\t"));
    thread::sleep(Duration::from_millis(500));
    f.run(&["down", "ta"], true);
    let followed = checked(follow.wait_with_output().unwrap(), true);
    assert_eq!(followed, accepted.repeat(60));

    f.run(&["remove", "ta"], true);
    assert!(!record.exists());
}

#[test]
fn completions_cover_the_command_tree() {
    let f = Fixture::new();
    for shell in ["powershell", "zsh"] {
        let script = f.run(&["completion", shell], true);
        for token in [
            "workspace",
            "dashboard",
            "env",
            "config",
            "completion",
            "--once",
            "--stdin",
            "--dry-run",
            "--program",
            "--startup-timeout",
            "--tail",
            "bootstrap",
            "disk",
            "clean",
            "--dependencies",
            "backup",
            "--include-servers",
        ] {
            assert!(script.contains(token), "{shell}: {token}");
        }
    }
}
fn probe(port: u16) -> Option<u32> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut pid = String::new();
    stream.read_to_string(&mut pid).ok()?;
    pid.parse().ok()
}
fn checked(out: Output, ok: bool) -> String {
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), ok, "{text}");
    text
}
struct Fixture {
    temp: TempDir,
    config: PathBuf,
    project: PathBuf,
    port: u16,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("설정 폴더");
        let root = temp.path().join("개발 폴더");
        let project = root.join("한글 앱");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("project marker"), "").unwrap();
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let f = Self {
            temp,
            config,
            project,
            port,
        };
        checked(
            f.cmd()
                .arg("init")
                .arg("--root")
                .arg(root)
                .args(["--editor", "code"])
                .output()
                .unwrap(),
            true,
        );
        fs::write(
            f.config.join("projects.toml"),
            "version=1\n[projects.test-app]\nkind='repo'\npath='한글 앱'\naliases=['ta']\n",
        )
        .unwrap();
        f.configure("fixture_launcher", port);
        f
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.env("DEV_CONFIG_DIR", &self.config)
            .env(FLAG, self.port.to_string())
            .stdin(Stdio::null());
        cmd
    }
    fn run(&self, args: &[&str], ok: bool) -> String {
        checked(self.cmd().args(args).output().unwrap(), ok)
    }
    fn configure(&self, test: &str, port: u16) {
        let exe = toml::Value::String(std::env::current_exe().unwrap().to_str().unwrap().into());
        fs::write(self.config.join("servers.toml"), format!("[servers.test-app]\nprogram={exe}\nargs=['--exact','{test}','--nocapture']\ncwd='.'\nport={port}\n")).unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.cmd().args(["down", "ta"]).output();
    }
}
struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn lifecycle_and_failure_recovery() {
    let f = Fixture::new();
    let files = ["projects.toml", "local.toml"];
    let before = files.map(|p| fs::read(f.config.join(p)).unwrap());
    // A separate server outside the managed tree must survive all operations.
    let note = f.temp.path().join("unmanaged port");
    let _unrelated = OwnedChild(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "fixture_listener", "--nocapture"])
            .env(FLAG, "0")
            .env("DEV_CLI_FIXTURE_PORT_FILE", &note)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    let other: u16 = loop {
        if let Some(port) = fs::read_to_string(&note).ok().and_then(|s| s.parse().ok()) {
            break port;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(25));
    };
    let outsider = probe(other).unwrap();
    f.run(&["up", "TA", "--dry-run"], true);
    f.run(&["restart", "TA", "--dry-run"], true);
    f.run(&["down", "TA", "--dry-run"], true);
    assert!(!f.config.join("runtime").exists());
    let a = f
        .cmd()
        .args(["up", "ta"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let b = f.cmd().args(["up", "test-app"]).output().unwrap();
    let a = a.wait_with_output().unwrap();
    assert_ne!(a.status.success(), b.status.success(), "{a:?} {b:?}");
    let first = probe(f.port).unwrap();
    let ps = f.run(&["ps"], true);
    assert!(
        ps.contains("test-app\trunning\t") && ps.contains(&f.port.to_string()),
        "{ps}"
    );
    let ports = f.run(&["ports"], true);
    assert!(
        ports
            .lines()
            .any(|s| s.starts_with(&format!("{}\t", f.port))
                && s.contains(&format!("\t{first}\t"))
                && s.ends_with("test-app"))
    );
    assert!(
        ports
            .lines()
            .any(|s| s.contains(&format!("\t{outsider}\t")) && s.ends_with('-'))
    );
    let log = f.run(&["logs", "TA"], true);
    assert!(log.contains("fixture stdout") && log.contains("fixture stderr"));
    assert_eq!(
        f.run(&["logs", "ta", "--tail", "1"], true).lines().count(),
        1
    );
    assert!(f.run(&["logs", "ta", "--tail", "0"], true).is_empty());
    f.run(&["down", "TA", "--dry-run"], true);
    assert_eq!(probe(f.port), Some(first));
    f.configure("fixture_launcher", other);
    assert!(
        f.run(&["restart", "ta"], false)
            .contains(&other.to_string())
    );
    assert_eq!(probe(f.port), Some(first));
    f.configure("fixture_launcher", f.port);
    f.run(&["restart", "ta"], true);
    let second = probe(f.port).unwrap();
    assert_ne!(first, second);
    let follow = f
        .cmd()
        .args(["logs", "ta", "--tail", "0", "--follow"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(probe(f.port), Some(second));
    f.run(&["down", "test-app"], true);
    assert!(checked(follow.wait_with_output().unwrap(), true).contains("client accepted"));
    assert_eq!(probe(f.port), None);
    f.configure("fixture_launcher", other);
    f.run(&["up", "ta"], false);
    assert_eq!(probe(other), Some(outsider));
    f.configure("nonexistent_test_exits_immediately", f.port);
    f.run(&["up", "ta"], false);
    assert!(f.run(&["ps"], true).contains("test-app\tfailed"));
    f.configure("fixture_launcher", f.port);
    f.run(&["up", "ta"], true);
    f.run(&["down", "ta"], true);
    // Simulate a persisted, recycled PID. A dead lease offers no authority to kill.
    let target = fs::read_dir(f.config.join("runtime"))
        .unwrap()
        .flatten()
        .find(|e| e.path().is_dir())
        .unwrap()
        .path();
    let record = target.join("state.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    state["phase"] = "Running".into();
    state["pid"] = outsider.into();
    fs::write(record, serde_json::to_vec(&state).unwrap()).unwrap();
    assert!(f.run(&["ps"], true).contains("test-app\tstale"));
    f.run(&["down", "ta"], true);
    assert_eq!(probe(other), Some(outsider));
    assert_eq!(probe(f.port), None);
    assert_eq!(files.map(|p| fs::read(f.config.join(p)).unwrap()), before);
    assert_eq!(fs::read_dir(&f.project).unwrap().count(), 1);
}

#[test]
fn node_detection_and_private_config() {
    let f = Fixture::new();
    fs::remove_file(f.config.join("servers.toml")).unwrap();
    fs::write(
        f.project.join("package.json"),
        r#"{"scripts":{"dev":"node server.js"}}"#,
    )
    .unwrap();
    fs::write(f.project.join("yarn.lock"), "").unwrap();
    fs::write(f.project.join("pnpm-lock.yaml"), "").unwrap();
    assert!(
        f.run(&["up", "ta", "--dry-run"], false)
            .contains("servers.toml")
    );
    fs::remove_file(f.project.join("yarn.lock")).unwrap();
    fs::write(
        f.project.join("package.json"),
        r#"{"scripts":{"dev":"node server.js"},"packageManager":"wget@1"}"#,
    )
    .unwrap();
    assert!(
        f.run(&["up", "ta", "--dry-run"], false)
            .contains("servers.toml")
    );
    let payload = "sentinel-never-export";
    fs::write(
        f.config.join("servers.toml"),
        format!("[servers.test-app]\nprogram='dev'\nargs=['{payload}']\nunknown='{payload}'"),
    )
    .unwrap();
    assert!(!f.run(&["up", "ta"], false).contains(payload));
    assert!(!f.config.join("runtime").exists());
}

#[test]
fn existing_catalog_names_and_aliases() {
    let f = Fixture::new();
    let contents = match std::env::var_os("DEV_CLI_TEST_SHARED_LIST") {
        Some(source) => fs::read_to_string(source).unwrap(),
        None => include_str!("../examples/projects.toml").into(),
    };
    fs::write(f.config.join("projects.toml"), &contents).unwrap();
    let shared: toml::Table = toml::from_str(contents.trim_start_matches('\u{feff}')).unwrap();
    let projects = shared["projects"].as_table().unwrap();
    assert!(!projects.is_empty());
    let ps = f.run(&["ps", "--all"], true);
    for (key, project) in projects {
        assert!(
            ps.lines()
                .any(|s| s.starts_with(&format!("{key}\tstopped\t")))
        );
        if let Some(aliases) = project.get("aliases") {
            for alias in aliases.as_array().unwrap() {
                let output = f.run(&["down", alias.as_str().unwrap(), "--dry-run"], true);
                assert!(output.contains(key), "{output}");
            }
        }
    }
    assert!(!f.config.join("runtime").exists());
}

#[test]
#[ignore = "requires node and npm on PATH"]
fn npm_project_without_device_override() {
    let f = Fixture::new();
    fs::remove_file(f.config.join("servers.toml")).unwrap();
    fs::write(
        f.project.join("package.json"),
        r#"{"name":"dev-cli-fixture","private":true,"scripts":{"dev":"node listener.cjs"}}"#,
    )
    .unwrap();
    fs::write(f.project.join("package-lock.json"), "{}").unwrap();
    fs::write(f.project.join("listener.cjs"), "const net = require('node:net'); net.createServer(c => c.end(String(process.pid))).listen(Number(process.env.DEV_CLI_FIXTURE_TCP_PORT), '127.0.0.1', () => console.log('fixture npm ready'));").unwrap();
    checked(
        f.cmd()
            .args(["up", "ta"])
            .env("npm_config_userconfig", f.temp.path().join("empty.npmrc"))
            .env(
                "npm_config_globalconfig",
                f.temp.path().join("empty-global.npmrc"),
            )
            .env("npm_config_cache", f.temp.path().join("npm-cache"))
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .output()
            .unwrap(),
        true,
    );
    let start = Instant::now();
    while probe(f.port).is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            f.run(&["logs", "ta"], true)
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert!(f.run(&["logs", "ta"], true).contains("fixture npm ready"));
    assert!(f.run(&["ps"], true).contains(&format!("\t{}\t", f.port)));
    f.run(&["down", "ta"], true);
    assert_eq!(probe(f.port), None);
}

#[cfg(windows)]
#[test]
fn server_survives_closing_the_callers_job() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{Foundation::CloseHandle, System::JobObjects::*};
    let f = Fixture::new();
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    assert!(!job.is_null());
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    assert_ne!(
        unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        },
        0
    );
    let mut member = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fixture_job_member", "--nocapture"])
        .env("DEV_CONFIG_DIR", &f.config)
        .env(FLAG, f.port.to_string())
        .env("DEV_CLI_FIXTURE_JOB_MEMBER", "1")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    assert_ne!(
        unsafe { AssignProcessToJobObject(job, member.as_raw_handle()) },
        0
    );
    writeln!(member.stdin.take().unwrap()).unwrap();
    assert!(member.wait().unwrap().success());
    unsafe { CloseHandle(job) };
    thread::sleep(Duration::from_secs(1));
    assert!(
        probe(f.port).is_some(),
        "호출자의 Job을 닫자 서버가 함께 종료되었습니다"
    );
}

#[cfg(unix)]
#[test]
fn descendants_outside_the_group_are_contained() {
    let f = Fixture::new();
    f.configure("fixture_detached_launcher", f.port);
    f.run(&["up", "ta"], true);
    assert!(probe(f.port).is_some());
    let port = format!("{}\t", f.port);
    assert!(
        f.run(&["ports"], true)
            .lines()
            .any(|l| l.starts_with(&port) && l.ends_with("test-app"))
    );
    f.run(&["down", "ta"], true);
    thread::sleep(Duration::from_secs(1));
    assert!(
        probe(f.port).is_none(),
        "그룹을 벗어난 하위 프로세스가 down 후에도 남았습니다"
    );
}

// Records `docker` calls and answers `compose ps` from a file, so no Docker install is needed.
struct FakeDocker {
    bin: PathBuf,
    log: PathBuf,
    ps: PathBuf,
}
impl FakeDocker {
    fn new(f: &Fixture) -> Self {
        let bin = f.temp.path().join("fake bin");
        fs::create_dir(&bin).unwrap();
        let docker = Self {
            log: f.temp.path().join("docker calls.txt"),
            ps: f.temp.path().join("docker ps.json"),
            bin,
        };
        fs::write(&docker.ps, "").unwrap();
        #[cfg(windows)]
        fs::write(
            docker.bin.join("docker.cmd"),
            "@echo off\r\necho %*>>\"%FAKE_DOCKER_LOG%\"\r\nif exist \"%FAKE_DOCKER_PS%.required\" if \"%DB_PASS%\"==\"\" (echo required variable DB_PASS is missing 1>&2 & exit /b 1)\r\nif exist \"%FAKE_DOCKER_PS%.invalid\" (echo invalid value: %DB_PASS% 1>&2 & exit /b 1)\r\nif \"%2\"==\"ps\" type \"%FAKE_DOCKER_PS%%COMPOSE_PROJECT_NAME%\"\r\nif \"%2\"==\"logs\" echo fake compose log\r\nexit /b 0\r\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = docker.bin.join("docker");
            fs::write(
                &script,
                "#!/bin/sh\necho \"$*\" >> \"$FAKE_DOCKER_LOG\"\n[ -e \"$FAKE_DOCKER_PS.required\" ] && [ -z \"$DB_PASS\" ] && echo required variable DB_PASS is missing >&2 && exit 1\n[ -e \"$FAKE_DOCKER_PS.invalid\" ] && echo \"invalid value: $DB_PASS\" >&2 && exit 1\n[ \"$2\" = ps ] && cat \"$FAKE_DOCKER_PS$COMPOSE_PROJECT_NAME\"\n[ \"$2\" = logs ] && echo fake compose log\nexit 0\n",
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        docker
    }
    fn run(&self, f: &Fixture, args: &[&str], ok: bool) -> String {
        let path = std::env::join_paths(
            std::iter::once(self.bin.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let out = f
            .cmd()
            .env("PATH", path)
            .env("FAKE_DOCKER_LOG", &self.log)
            .env("FAKE_DOCKER_PS", &self.ps)
            .env_remove("DB_PASS")
            .env_remove("COMPOSE_PROJECT_NAME")
            .args(args)
            .output()
            .unwrap();
        checked(out, ok)
    }
    /// A file next to the `ps` answer: `.required` or `.invalid` make calls fail, and any other
    /// suffix is the answer for that COMPOSE_PROJECT_NAME.
    fn beside(&self, suffix: &str) -> PathBuf {
        let mut path = self.ps.clone().into_os_string();
        path.push(suffix);
        path.into()
    }
    fn calls(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }
}

#[test]
fn compose_services_follow_their_project() {
    let f = Fixture::new();
    let docker = FakeDocker::new(&f);
    let set = ["config", "test-db", "set", "--project", "ta"];
    docker.run(&f, &[&set[..], &["--compose", "-x"]].concat(), false);
    docker.run(
        &f,
        &[&set[..], &["--compose", "db", "--program", "node"]].concat(),
        false,
    );
    docker.run(
        &f,
        &[&set[..], &["--compose", "db", "--port", "3306"]].concat(),
        true,
    );
    assert!(
        docker
            .run(&f, &["config", "test-db"], true)
            .contains("compose: db")
    );
    assert!(
        docker
            .run(&f, &["ps", "--all"], true)
            .contains("  └ test-db\tstopped\t")
    );

    // The project name starts its compose services first, then its own server.
    let up = docker.run(&f, &["up", "ta"], true);
    assert!(
        docker
            .calls()
            .contains("compose up -d --wait --wait-timeout 20 db"),
        "{}",
        docker.calls()
    );
    assert!(
        up.find("test-db").unwrap() < up.find("test-app").unwrap(),
        "{up}"
    );
    assert!(probe(f.port).is_some());
    fs::write(
        &docker.ps,
        r#"{"Service":"db","State":"running","Health":"healthy","Publishers":[{"URL":"0.0.0.0","TargetPort":3306,"PublishedPort":3306,"Protocol":"tcp"}]}"#,
    )
    .unwrap();
    let ps = docker.run(&f, &["ps"], true);
    assert!(
        ps.contains("test-app\trunning\t") && ps.contains("  └ test-db\trunning\t-\t3306"),
        "{ps}"
    );
    assert!(
        docker
            .run(&f, &["logs", "test-db", "--tail", "5"], true)
            .contains("fake compose log")
    );
    assert!(docker.calls().contains("compose logs --tail 5 db"));
    // Workspaces track supervised servers only.
    docker.run(&f, &["workspace", "create", "grp", "test-db"], false);

    // Down stops the project's own server before its compose services.
    let down = docker.run(&f, &["down", "ta"], true);
    assert!(probe(f.port).is_none());
    assert!(
        docker.calls().trim_end().ends_with("compose stop db"),
        "{}",
        docker.calls()
    );
    assert!(
        down.find("test-app").unwrap() < down.find("test-db").unwrap(),
        "{down}"
    );

    // Without a configured own server, the project starts its other servers.
    docker.run(&f, &["config", "ta", "unset"], true);
    let up = docker.run(&f, &["up", "ta"], true);
    assert!(up.contains("test-db: up") && !up.contains("건너뜀"), "{up}");
    docker.run(&f, &["down", "ta"], true);
}

// Status queries see the same compose project and variables as `dev up`.
#[test]
fn compose_status_uses_the_variables_of_its_server() {
    let f = Fixture::new();
    let docker = FakeDocker::new(&f);
    fs::write(
        f.config.join("servers.toml"),
        "[servers.db-a]\nproject='test-app'\ncompose='db'\n[servers.db-b]\nproject='test-app'\ncompose='db'\n",
    )
    .unwrap();
    fs::write(docker.beside(".required"), "").unwrap();
    let ps = docker.run(&f, &["ps"], true);
    assert!(ps.contains("db-a\tunknown\t"), "{ps}");

    set_variable(&f, "ta", "DB_PASS", "fixture-pass");
    docker.run(&f, &["up", "ta"], true);
    let running = r#"{"Service":"db","State":"running","Publishers":[{"PublishedPort":3306}]}"#;
    fs::write(&docker.ps, running).unwrap();
    let ps = docker.run(&f, &["ps"], true);
    assert!(
        ps.contains("test-app\trunning\t") && ps.contains("db-a\trunning\t-\t3306"),
        "{ps}"
    );
    fs::write(&docker.ps, "").unwrap();
    let ps = docker.run(&f, &["ps", "--all"], true);
    assert!(ps.contains("db-a\tstopped\t"), "{ps}");

    // The value set on the server wins, and servers in one folder can be separate projects.
    set_variable(&f, "ta", "COMPOSE_PROJECT_NAME", "one");
    set_variable(&f, "db-b", "COMPOSE_PROJECT_NAME", "two");
    fs::write(docker.beside("one"), "").unwrap();
    fs::write(docker.beside("two"), running).unwrap();
    let ps = docker.run(&f, &["ps"], true);
    assert!(
        ps.contains("test-app\tpartial\t")
            && ps.contains("db-a\tstopped\t")
            && ps.contains("db-b\trunning\t"),
        "{ps}"
    );
    let dashboard = docker.run(&f, &["dashboard", "--once"], true);
    assert!(dashboard.contains("서버 db-b   running"), "{dashboard}");
    docker.run(&f, &["workspace", "create", "grp", "ta"], true);
    let status = docker.run(&f, &["workspace", "status", "grp"], true);
    assert!(status.contains("test-app\tpartial\t"), "{status}");
    let refused = docker.run(&f, &["remove", "ta"], false);
    assert!(
        refused.contains("실행 중인 서버") && refused.contains(": db-b."),
        "{refused}"
    );

    // Docker can quote a value in its errors. Even a short one stays out of the output.
    fs::write(docker.beside(".invalid"), "").unwrap();
    for value in ["fixture-pass", "pw-1"] {
        set_variable(&f, "ta", "DB_PASS", value);
        for (args, ok) in [
            (&["ps"][..], true),
            (&["dashboard", "--once"], true),
            (&["up", "db-a"], false),
            (&["down", "db-a"], false),
            (&["logs", "db-a"], false),
            (&["remove", "ta", "--dry-run"], true),
        ] {
            let output = docker.run(&f, args, ok);
            // Logs keep their rule of leaving values below 8 bytes readable.
            if args[0] == "logs" && value.len() < 8 {
                continue;
            }
            assert!(!output.contains(value), "{args:?}\n{output}");
            if args[0] != "dashboard" {
                assert!(
                    output.contains("invalid value: ********"),
                    "{args:?}\n{output}"
                );
            }
        }
    }
    // As before, a status that cannot be read does not block the removal.
    docker.run(&f, &["remove", "ta"], true);
}

#[test]
fn project_without_own_server_summarizes_its_servers() {
    let f = Fixture::new();
    let docker = FakeDocker::new(&f);
    // The own server leaves a stopped record behind, which must not hide the summary.
    docker.run(&f, &["up", "ta"], true);
    docker.run(&f, &["down", "ta"], true);
    for service in ["db", "redis"] {
        docker.run(
            &f,
            &[
                "config",
                &format!("test-{service}"),
                "set",
                "--project",
                "ta",
                "--compose",
                service,
            ],
            true,
        );
    }
    let running = |services: &[&str]| {
        let rows: Vec<_> = services
            .iter()
            .map(|s| format!(r#"{{"Service":"{s}","State":"running"}}"#))
            .collect();
        fs::write(&docker.ps, rows.join("\n")).unwrap();
    };
    let shows = |phase: &str| {
        let ps = docker.run(&f, &["ps", "--all"], true);
        assert!(ps.contains(&format!("\ntest-app\t{phase}\t-\t-\t")), "{ps}");
        let dashboard = docker.run(&f, &["dashboard", "--once"], true);
        assert!(
            dashboard.contains(&format!("\ntest-app   {phase}   ")),
            "{dashboard}"
        );
        dashboard
    };
    // A project with its own server keeps reporting that server.
    running(&["db", "redis"]);
    shows("stopped");

    docker.run(&f, &["config", "ta", "unset"], true);
    let dashboard = shows("running");
    assert!(!dashboard.contains("설정 필요"), "{dashboard}");
    docker.run(&f, &["workspace", "create", "grp", "ta"], true);
    assert!(
        docker
            .run(&f, &["workspace", "status", "grp"], true)
            .contains("test-app\trunning\t")
    );
    running(&["db"]);
    shows("partial");
    running(&[]);
    shows("stopped");

    // A detected dev script would start the same apps again, so it does not run either.
    running(&["db", "redis"]);
    fs::write(
        f.project.join("package.json"),
        r#"{"scripts":{"dev":"node server.js"}}"#,
    )
    .unwrap();
    let dashboard = shows("running");
    assert!(dashboard.contains("추가 서버만 실행"), "{dashboard}");
    for action in ["up", "restart"] {
        let output = docker.run(&f, &[action, "ta", "--dry-run"], true);
        assert!(
            output.contains("test-db: ") && !output.contains("test-app"),
            "{output}"
        );
    }

    // With one additional server left, the project name still starts only that server.
    docker.run(&f, &["config", "test-redis", "unset"], true);
    let up = docker.run(&f, &["up", "ta", "--dry-run"], true);
    assert!(up.contains("test-db: ") && !up.contains("test-app"), "{up}");

    // Without additional servers, detection and its guidance stay.
    docker.run(&f, &["config", "test-db", "unset"], true);
    shows("stopped");
    fs::write(f.project.join("package.json"), "{}").unwrap();
    let up = docker.run(&f, &["up", "ta"], false);
    assert!(up.contains("scripts.dev가 없습니다"), "{up}");
    fs::remove_file(f.project.join("package.json")).unwrap();
    let up = docker.run(&f, &["up", "ta"], false);
    assert!(up.contains("package.json을 읽을 수 없습니다"), "{up}");
    shows("stopped");
}
