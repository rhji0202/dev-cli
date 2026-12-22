mod compose;
pub mod dashboard;
mod listeners;
mod log;
mod plan;
mod removal;
mod tree;
pub mod workspace;
pub use plan::{config, find, inherited, server_project};
pub use removal::{Removal, removal};

use crate::{
    Error, Result,
    catalog::{Catalog, config_dir, valid_name},
    cli::ServerTarget,
    environment::Variables,
    safe_fs::error,
};
use plan::Plan;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, BufRead, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

const POLL: Duration = Duration::from_millis(80);
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Restart,
}

#[derive(Serialize, Deserialize)]
struct Launch {
    name: String,
    id: String,
    plan: Plan,
    env: Variables,
    workspace: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct State {
    name: String,
    id: String,
    supervisor: u32,
    pid: Option<u32>,
    phase: Phase,
    detail: String,
    #[serde(default)]
    workspace: Option<String>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Starting,
    Running,
    Stopped,
    Failed,
}

struct Target {
    dir: PathBuf,
}

// On Windows a reader can briefly see ACCESS_DENIED while another process
// replaces or unlinks a file that was open. Keep the atomic rename protocol.
fn runtime_io<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match op() {
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(20))
            }
            result => return result,
        }
    }
}

impl Target {
    fn new(runtime: &Path, name: &str) -> Self {
        // Catalog names can contain separators, reserved DOS names and punctuation.
        let key: String = name
            .to_lowercase()
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Self {
            dir: runtime.join(format!("p-{key}")),
        }
    }
    fn state(&self) -> Result<Option<State>> {
        match runtime_io(|| fs::read(self.dir.join("state.json"))) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| Error::run("서버 상태 기록을 읽을 수 없습니다.")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::run(format!("state.json 읽기 실패: {e}"))),
        }
    }
    fn write(&self, file: &str, bytes: &[u8]) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(error)?;
        tmp.write_all(bytes).map_err(error)?;
        let mut staged = Some(tmp.into_temp_path());
        runtime_io(
            || match staged.take().unwrap().persist(self.dir.join(file)) {
                Ok(()) => Ok(()),
                Err(e) => {
                    staged = Some(e.path);
                    Err(e.error)
                }
            },
        )
        .map_err(|e| Error::run(format!("{file} 교체 실패: {e}")))
    }
    fn save(&self, state: &State) -> Result<()> {
        self.write(
            "state.json",
            &serde_json::to_vec(state).map_err(|e| Error::run(e.to_string()))?,
        )
    }
    fn requested(&self, id: &str) -> Result<bool> {
        match runtime_io(|| fs::read(self.dir.join("request"))) {
            Ok(bytes) => Ok(bytes == id.as_bytes()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::run(format!("request 읽기 실패: {e}"))),
        }
    }
    fn held(&self) -> Result<bool> {
        let file = match File::open(self.dir.join("lease")) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(error(e)),
        };
        match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(fs::TryLockError::WouldBlock) => Ok(true),
            Err(fs::TryLockError::Error(e)) => Err(error(e)),
        }
    }
    fn stop(&self) -> Result<()> {
        match runtime_io(|| fs::remove_file(self.dir.join("request"))) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(error(e)),
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.held()? {
            if Instant::now() >= deadline {
                return Err(Error::run(
                    "감시 프로세스의 종료를 확인하지 못했습니다. dev ps를 확인하세요.",
                ));
            }
            thread::sleep(POLL);
        }
        self.check_orphan()?;
        if let Some(mut state) = self.state()?
            && matches!(state.phase, Phase::Starting | Phase::Running)
        {
            state.phase = Phase::Stopped;
            state.pid = None;
            self.save(&state)?;
        }
        Ok(())
    }
    fn check_orphan(&self) -> Result<()> {
        #[cfg(unix)]
        if let Some(state) = self.state()?
            && matches!(state.phase, Phase::Starting | Phase::Running)
            && tree::group_remains(state.supervisor)
        {
            return Err(Error::run(
                "감시 프로세스 없이 그룹이 남았습니다. 소유권을 확인할 수 없어 수동 확인이 필요합니다.",
            ));
        }
        Ok(())
    }
}

fn private_dir(path: &Path) -> Result<()> {
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(path)
                    .is_ok_and(|m| m.is_dir() && !crate::init::link(&m)) =>
        {
            Ok(())
        }
        Err(e) => Err(error(e)),
    }
}
fn lock_file(path: PathBuf) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(error)
}

// Use the recorded canonical name for cleanup even after removing the catalog entry.
fn canonical(catalog: &Catalog, dir: &Path, name: &str, allow_removed: bool) -> Result<String> {
    match find(catalog, dir, name) {
        Ok(key) => Ok(key),
        Err(_) if allow_removed && valid_name(name) => Target::new(&dir.join("runtime"), name)
            .state()?
            .filter(|s| s.name.to_lowercase() == name.to_lowercase())
            .map(|s| s.name)
            .ok_or_else(|| Error::config("미등록 이름이거나 서버 기록이 없습니다.")),
        Err(e) => Err(e),
    }
}

/// The project of the current folder, with a notice that names it.
fn current(catalog: &Catalog) -> Result<(String, String)> {
    let name = catalog.current()?;
    let notice = format!(
        "현재 폴더의 프로젝트: {name} ({})",
        catalog.path(name).display()
    );
    Ok((name.to_owned(), notice))
}

/// A project name acts on all of the project's servers; down runs in reverse start order.
pub fn action(args: ServerTarget, action: Action) -> Result<()> {
    let config = config_dir()?;
    let catalog = Catalog::load()?;
    let name = match &args.name {
        Some(name) => canonical(&catalog, &config, name, matches!(action, Action::Down))?,
        None => {
            let (name, notice) = current(&catalog)?;
            println!("{notice}");
            name
        }
    };
    let mut servers = selected(&catalog, &config, &name, action)?;
    if servers == [name.as_str()] {
        return one(&catalog, &config, &name, action, args.dry_run, false);
    }
    if action == Action::Down {
        servers.reverse();
    }
    let failures: Vec<_> = servers
        .iter()
        .filter_map(|server| {
            one(&catalog, &config, server, action, args.dry_run, true)
                .err()
                .map(|e| e.message)
        })
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(Error::run(failures.join("\n")))
    }
}

/// The servers a name stands for, in start order. A project stands for all of its servers, but
/// one with additional servers starts its own server only if servers.toml configures it.
fn selected(catalog: &Catalog, config: &Path, name: &str, action: Action) -> Result<Vec<String>> {
    if catalog.owner(name) != Some(name) {
        return Ok(vec![name.to_owned()]);
    }
    let mut servers = plan::project_servers(catalog, config, name)?;
    if servers.len() > 1 && action != Action::Down && plan::implicit(catalog, config, name)? {
        servers.retain(|server| server != name);
    }
    Ok(servers)
}

// In a project batch, a running server is kept.
fn one(
    catalog: &Catalog,
    config: &Path,
    name: &str,
    action: Action,
    dry_run: bool,
    batch: bool,
) -> Result<()> {
    let runtime = config.join("runtime");
    let compose = plan::compose_servers(config)?.iter().any(|s| s == name);
    let plan = if action == Action::Down && !compose {
        None
    } else {
        Some(plan::resolve(catalog, name, config)?)
    };
    if let Some(plan) = plan.as_ref().filter(|p| p.compose.is_some()) {
        let env = plan::variables(catalog, config, name)?;
        println!(
            "{name}: {} compose {} (cwd {}, 예상 TCP {})",
            match action {
                Action::Up => "up",
                Action::Down => "down",
                Action::Restart => "restart",
            },
            plan.compose.as_deref().unwrap_or_default(),
            plan.cwd.display(),
            plan.port.map_or_else(|| "-".into(), |n| n.to_string())
        );
        if dry_run {
            println!("dry-run");
            return Ok(());
        }
        let _lock = control(&runtime, false)?;
        if action != Action::Up {
            compose::down(name, plan, &env)?;
        }
        return if action == Action::Down {
            Ok(())
        } else {
            compose::up(name, plan, &env)
        };
    }
    let name = name.to_owned();
    let target = Target::new(&runtime, &name);
    if plan.is_none() && !target.dir.try_exists().map_err(error)? {
        println!("{name}: stopped");
        return Ok(());
    }
    let _lock = control(&runtime, dry_run)?;
    let active = target.held()?;
    if !active {
        target.check_orphan()?;
    }
    if active && matches!(action, Action::Up) {
        if batch {
            println!("{name}: 기존 서버 유지");
            return Ok(());
        }
        return Err(Error::run(format!("{name}: 이미 실행 중입니다.")));
    }
    if let Some(ref plan) = plan {
        check_port(plan, &target, active)?;
        println!(
            "{name}: {} {} (cwd {}, 예상 TCP {})",
            if matches!(action, Action::Restart) {
                "restart"
            } else {
                "up"
            },
            plan.program.display(),
            plan.cwd.display(),
            plan.port
                .map_or_else(|| "자동 조회".into(), |n| n.to_string())
        );
    } else {
        println!("{name}: down");
    }
    let env = plan
        .as_ref()
        .map(|_| plan::variables(catalog, config, &name))
        .transpose()?
        .unwrap_or_default();
    if dry_run {
        println!("dry-run");
        return Ok(());
    }
    private_dir(&target.dir)?;
    if !matches!(action, Action::Up) {
        target.stop()?;
    }
    if let Some(plan) = plan {
        start(&target, name, plan, env, None)?;
    } else {
        println!("{name}: stopped");
    }
    Ok(())
}

pub(crate) fn maintenance_lock(runtime: &Path, apply: bool) -> Result<Option<File>> {
    crate::safe_fs::inspect(&runtime.join("control.lock"))?;
    control(runtime, !apply)
}

pub(crate) fn check_idle(runtime: &Path) -> Result<()> {
    if crate::safe_fs::inspect(runtime)?.is_none() {
        return Ok(());
    }
    // A plan may use another project's cwd. Protect all managed servers.
    for item in fs::read_dir(runtime).map_err(error)? {
        let item = item.map_err(error)?;
        if !item.file_name().to_string_lossy().starts_with("p-") {
            continue;
        }
        let target = Target { dir: item.path() };
        for file in ["lease", "state.json", "request"] {
            crate::safe_fs::inspect(&target.dir.join(file))?;
        }
        if target.held()?
            || target
                .state()?
                .is_some_and(|s| matches!(s.phase, Phase::Running | Phase::Starting))
        {
            return Err(Error::run("실행 중이거나 상태가 불명확한 서버"));
        }
    }
    Ok(())
}

fn control(runtime: &Path, dry: bool) -> Result<Option<File>> {
    if dry {
        return Ok(None);
    }
    private_dir(runtime)?;
    let lock = lock_file(runtime.join("control.lock"))?;
    lock.lock().map_err(error)?;
    Ok(Some(lock))
}

fn check_port(plan: &Plan, target: &Target, active: bool) -> Result<()> {
    if let Some(port) = plan.port {
        let previous = target.state()?;
        for row in listeners::snapshot()?
            .into_iter()
            .filter(|r| r.port == port)
        {
            if !active
                || !previous
                    .as_ref()
                    .is_some_and(|s| tree::contains(&s.id, s.supervisor, row.pid))
            {
                return Err(Error::run(format!(
                    "TCP {port} 포트 사용 중 (PID {}).",
                    row.pid
                )));
            }
        }
    }
    Ok(())
}

fn start(
    target: &Target,
    name: String,
    plan: Plan,
    env: Variables,
    workspace: Option<String>,
) -> Result<()> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::run("실행 ID를 생성할 수 없습니다."))?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let launch = Launch {
        name,
        id,
        plan,
        env,
        workspace,
    };
    target.write("request", launch.id.as_bytes())?;
    let result = (|| {
        let mut cmd = Command::new(std::env::current_exe().map_err(error)?);
        cmd.arg("__supervise")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut supervisor = tree::spawn(&mut cmd).map_err(error)?;
        serde_json::to_writer(supervisor.stdin.take().unwrap(), &launch)
            .map_err(|_| Error::run("감시 프로세스에 실행 계획을 전달하지 못했습니다."))?;
        let deadline =
            Instant::now() + Duration::from_secs(launch.plan.startup) + Duration::from_secs(8);
        loop {
            if let Some(state) = target.state()?
                && state.id == launch.id
            {
                match state.phase {
                    Phase::Running if target.held()? => {
                        println!("{}: running PID {}", launch.name, state.pid.unwrap_or(0));
                        return Ok(());
                    }
                    Phase::Failed => return Err(Error::run(state.detail)),
                    _ => (),
                }
            }
            if supervisor.try_wait().map_err(error)?.is_some() {
                let detail = target
                    .state()?
                    .filter(|s| s.id == launch.id && !s.detail.is_empty())
                    .map(|s| s.detail);
                return Err(Error::run(detail.unwrap_or_else(|| {
                    "감시 프로세스가 시작 중 종료되었습니다.".into()
                })));
            }
            if Instant::now() >= deadline {
                return Err(Error::run("서버 시작 확인 시간 초과"));
            }
            thread::sleep(POLL);
        }
    })();
    if result.is_err() {
        target.stop()?;
    }
    result
}

pub fn supervise() -> Result<()> {
    let launch: Launch = serde_json::from_reader(io::stdin().lock())
        .map_err(|_| Error::run("실행 계획을 읽을 수 없습니다."))?;
    if !valid_name(&launch.name)
        || launch.id.len() != 32
        || !launch.id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Error::config("잘못된 실행 식별자입니다."));
    }
    let target = Target::new(&config_dir()?.join("runtime"), &launch.name);
    let lease = lock_file(target.dir.join("lease"))?;
    lease
        .try_lock()
        .map_err(|_| Error::run("감시 잠금이 사용 중입니다."))?;
    if !target.requested(&launch.id)? {
        return Ok(());
    }
    let mut state = State {
        name: launch.name,
        id: launch.id,
        pid: None,
        supervisor: std::process::id(),
        phase: Phase::Starting,
        detail: String::new(),
        workspace: launch.workspace,
    };
    target.save(&state)?;
    let _tree = match tree::Tree::enter(&state.id) {
        Ok(tree) => tree,
        Err(e) => {
            state.phase = Phase::Failed;
            state.detail = format!("격리된 서버 그룹을 생성할 수 없습니다: {e}");
            return target.save(&state);
        }
    };
    let result = run_child(&target, &mut state, launch.plan, launch.env);
    match result {
        Ok(()) => state.phase = Phase::Stopped,
        Err(e) => {
            state.phase = Phase::Failed;
            state.detail = e.message;
        }
    }
    target.save(&state)
    // The tree guard terminates this supervisor and its group while the lease is still held.
}

fn run_child(target: &Target, state: &mut State, plan: Plan, env: Variables) -> Result<()> {
    for path in log::paths(&target.dir) {
        crate::safe_fs::inspect(&path)?;
    }
    let mut log = log::Log::open(&target.dir, log::LIMIT).map_err(error)?;
    log.start();
    let mut cmd = Command::new(plan.program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .args(plan.args)
        .envs(&env)
        .current_dir(plan.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(error)?;
    let readers = record(&mut child, log, &env);
    state.pid = Some(child.id());
    target.save(state)?;
    let startup = Duration::from_secs(plan.startup);
    let result = monitor(target, state, &mut child, plan.port, startup);
    // Keep the last lines of a server that exited; a running tree is stopped without waiting.
    if child.try_wait().is_ok_and(|s| s.is_some()) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while readers.iter().any(|r| !r.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
    }
    result
}

// The shortest value masked in logs. Shorter ones, such as 1 or true, would garble them.
const LOGGED_SECRET: usize = 8;

/// Lines of environment values with at least `min` bytes, longest first.
fn secrets(env: &Variables, min: usize) -> Vec<Vec<u8>> {
    let mut secrets: Vec<Vec<u8>> = env
        .values()
        .flat_map(|v| v.split(['\r', '\n']))
        .filter(|v| v.len() >= min)
        .map(|v| v.as_bytes().to_vec())
        .collect();
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    secrets
}

// All output passes through the supervisor, which can then replace the log file between two
// lines. A server that writes to the file itself would go on writing to the old one.
//
// Device environment values can be secrets. Values of 8 bytes or more are
// replaced line by line before the output reaches server.log. The output is
// masked one line at a time, so each line of a multi-line value counts by itself.
fn record(child: &mut Child, log: log::Log, env: &Variables) -> Vec<JoinHandle<()>> {
    let secrets = Arc::new(secrets(env, LOGGED_SECRET));
    let log = Arc::new(Mutex::new(log));
    let streams: [Box<dyn Read + Send>; 2] = [
        Box::new(child.stdout.take().unwrap()),
        Box::new(child.stderr.take().unwrap()),
    ];
    streams
        .into_iter()
        .map(|stream| {
            let (log, secrets) = (log.clone(), secrets.clone());
            thread::spawn(move || {
                copy_masked(stream, &secrets, |masked| {
                    if let Ok(mut log) = log.lock() {
                        log.write(masked);
                    }
                })
            })
        })
        .collect()
}

fn copy_masked(stream: impl Read, secrets: &[Vec<u8>], mut write: impl FnMut(&[u8])) {
    let mut reader = io::BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader).take(64 * 1024).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => write(&mask(&line, secrets)),
        }
    }
}

fn mask(line: &[u8], secrets: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let mut rest = line;
    'scan: while let Some((&first, tail)) = rest.split_first() {
        for secret in secrets {
            if rest.starts_with(secret) {
                out.extend_from_slice(b"********");
                rest = &rest[secret.len()..];
                continue 'scan;
            }
        }
        out.push(first);
        rest = tail;
    }
    out
}
fn monitor(
    target: &Target,
    state: &mut State,
    child: &mut Child,
    expected: Option<u16>,
    startup: Duration,
) -> Result<()> {
    let start = Instant::now();
    loop {
        if !target.requested(&state.id)? {
            return Ok(());
        }
        if let Some(status) = child.try_wait().map_err(error)? {
            return Err(Error::run(format!(
                "서버 종료 ({status}). dev logs로 출력을 확인하세요."
            )));
        }
        if state.phase == Phase::Starting && start.elapsed() >= Duration::from_millis(650) {
            let ready = match expected {
                None => true,
                Some(port) => listeners::snapshot()?
                    .iter()
                    .any(|r| r.port == port && tree::contains(&state.id, state.supervisor, r.pid)),
            };
            if ready {
                state.phase = Phase::Running;
                target.save(state)?;
            } else if start.elapsed() > startup {
                return Err(Error::run(
                    "예상 TCP 포트를 서버 그룹에서 확인하지 못했습니다. dev logs를 확인하세요.",
                ));
            }
        }
        thread::sleep(POLL);
    }
}

fn states(runtime: &Path) -> Result<BTreeMap<String, (State, bool)>> {
    let mut states = BTreeMap::new();
    if runtime.try_exists().map_err(error)? {
        for item in fs::read_dir(runtime).map_err(error)? {
            let item = item.map_err(error)?;
            if !item.file_name().to_string_lossy().starts_with("p-")
                || !item.file_type().map_err(error)?.is_dir()
            {
                continue;
            }
            let target = Target { dir: item.path() };
            if let Some(state) = target.state()? {
                states.insert(state.name.clone(), (state, target.held()?));
            }
        }
    }
    Ok(states)
}

#[derive(Clone)]
pub struct ServerRow {
    pub phase: &'static str,
    pub pid: Option<u32>,
    pub ports: String,
    pub detail: String,
    pub workspace: Option<String>,
}
impl Default for ServerRow {
    fn default() -> Self {
        Self {
            phase: "stopped",
            pid: None,
            ports: "-".into(),
            detail: String::new(),
            workspace: None,
        }
    }
}

fn overview(catalog: &Catalog, ports: bool) -> Result<BTreeMap<String, ServerRow>> {
    let config = config_dir()?;
    let states = states(&config.join("runtime"))?;
    let rows = listeners::snapshot()?;
    let mut observed = BTreeMap::<String, BTreeSet<u16>>::new();
    if ports {
        println!("TCP\t주소\tPID\t프로세스\t관리 프로젝트");
    }
    for row in rows {
        let owner = states
            .iter()
            .find(|(_, (s, held))| *held && tree::contains(&s.id, s.supervisor, row.pid))
            .map(|(key, _)| key.as_str());
        if ports {
            println!(
                "{}\t{}\t{}\t{}\t{}",
                row.port,
                row.address,
                row.pid,
                row.process,
                owner.unwrap_or("-")
            );
        }
        if let Some(key) = owner {
            observed.entry(key.to_owned()).or_default().insert(row.port);
        }
    }
    let compose = if ports {
        BTreeMap::new()
    } else {
        compose::status(catalog, &config, plan::compose_servers(&config)?)
    };
    let mut overview: BTreeMap<_, _> = states
        .into_iter()
        .map(|(key, (s, held))| {
            let phase = match (&s.phase, held) {
                (Phase::Failed, _) => "failed",
                (Phase::Stopped, _) => "stopped",
                (_, false) => "stale",
                (Phase::Starting, true) => "starting",
                (Phase::Running, true) => "running",
            };
            let ports = observed
                .get(&key)
                .map(|p| p.iter().map(u16::to_string).collect::<Vec<_>>().join(","))
                .unwrap_or_else(|| "-".into());
            (
                key,
                ServerRow {
                    phase,
                    pid: if held { s.pid } else { None },
                    ports,
                    detail: s.detail,
                    workspace: if held { s.workspace } else { None },
                },
            )
        })
        .chain(compose)
        .collect();
    if !ports {
        summarize(catalog, &config, &mut overview)?;
    }
    Ok(overview)
}

/// A project without its own servers.toml entry shows the combined phase of its named servers.
fn summarize(
    catalog: &Catalog,
    config: &Path,
    rows: &mut BTreeMap<String, ServerRow>,
) -> Result<()> {
    let mut projects = BTreeMap::<String, (Vec<&'static str>, Vec<Option<String>>)>::new();
    for (server, project) in plan::named(catalog, config)? {
        let row = rows.get(&server).cloned().unwrap_or_default();
        let (phases, groups) = projects.entry(project).or_default();
        phases.push(row.phase);
        groups.push(row.workspace);
    }
    for (project, (phases, mut groups)) in projects {
        // An own server that is still up, such as one started before its settings were
        // removed, keeps its own row.
        if rows
            .get(&project)
            .is_some_and(|row| !matches!(row.phase, "stopped" | "failed"))
            || !catalog.projects.contains_key(&project)
            || !plan::implicit(catalog, config, &project)?
        {
            continue;
        }
        let phase = if phases.iter().all(|phase| *phase == phases[0]) {
            phases[0]
        } else if phases.iter().any(|p| matches!(*p, "running" | "starting")) {
            "partial"
        } else {
            "stopped"
        };
        groups.dedup();
        rows.insert(
            project,
            ServerRow {
                phase,
                // A group owns the project only when it owns every server.
                workspace: groups.pop().flatten().filter(|_| groups.is_empty()),
                ..ServerRow::default()
            },
        );
    }
    Ok(())
}

pub fn ports() -> Result<()> {
    overview(&Catalog::load()?, true).map(drop)
}

/// Lists projects with their named servers as an indented tree below each project. Projects
/// whose servers are all stopped are only counted, unless `all` is set.
pub fn list(all: bool) -> Result<()> {
    let catalog = Catalog::load()?;
    let states = overview(&catalog, false)?;
    let named: Vec<_> = plan::named(&catalog, &config_dir()?)?
        .into_iter()
        .filter(|(_, project)| catalog.projects.contains_key(project))
        .collect();
    let row = |key: &str| states.get(key).cloned().unwrap_or_default();
    let cells = |prefix: &str, key: &str| {
        let row = row(key);
        [
            format!("{prefix}{key}"),
            row.phase.into(),
            row.pid.map_or_else(|| "-".into(), |p| p.to_string()),
            row.ports,
            row.detail,
        ]
    };
    let mut rows = vec![["프로젝트", "상태", "PID", "TCP", "진단"].map(str::to_owned)];
    let mut hidden = 0;
    for key in catalog
        .projects
        .keys()
        .chain(states.keys())
        .filter(|key| !named.iter().any(|(server, _)| server == *key))
        .collect::<BTreeSet<_>>()
    {
        let servers: Vec<_> = named.iter().filter(|(_, p)| p == key).collect();
        // A failed server can leave its project summarized as stopped, so look at every row.
        if !all
            && servers
                .iter()
                .map(|(server, _)| server)
                .chain([key])
                .all(|name| row(name).phase == "stopped")
        {
            hidden += 1;
            continue;
        }
        rows.push(cells("", key));
        for (i, (server, _)) in servers.iter().enumerate() {
            let last = i + 1 == servers.len();
            rows.push(cells(if last { "  └ " } else { "  ├ " }, server));
        }
    }
    let notice = if hidden > 0 {
        Some(format!(
            "서버가 모두 멈춘 프로젝트 {hidden}개를 숨겼습니다. 전체 보기: dev ps --all"
        ))
    } else if rows.len() == 1 {
        Some("등록된 프로젝트가 없습니다. dev add로 등록하세요.".into())
    } else {
        None
    };
    if io::stdout().is_terminal() {
        if rows.len() > 1 {
            print!("{}", aligned(&rows));
        }
        if let Some(notice) = notice {
            println!("{notice}");
        }
    } else {
        // Scripts read this table, so its format stays and the notice goes elsewhere.
        for row in rows {
            println!("{}", row.join("\t"));
        }
        if let Some(notice) = notice {
            eprintln!("{notice}");
        }
    }
    Ok(())
}

/// Pads all but the last column to its widest cell. Hangul takes two terminal columns.
fn aligned<const N: usize>(rows: &[[String; N]]) -> String {
    let widths: [usize; N] =
        std::array::from_fn(|i| rows.iter().map(|row| row[i].width()).max().unwrap_or(0));
    let mut text = String::new();
    for row in rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(widths) {
            line.push_str(cell);
            line.push_str(&" ".repeat(width - cell.width() + 2));
        }
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

pub fn logs(name: Option<&str>, tail: usize, follow: bool) -> Result<()> {
    let dir = config_dir()?;
    let runtime = dir.join("runtime");
    let catalog = Catalog::load()?;
    let name = match name {
        Some(name) => canonical(&catalog, &dir, name, true)?,
        None => {
            let (name, notice) = current(&catalog)?;
            // Standard output carries only the log.
            eprintln!("{notice}");
            name
        }
    };
    if plan::compose_servers(&dir)?.contains(&name) {
        let plan = plan::resolve(&catalog, &name, &dir)?;
        let env = plan::variables(&catalog, &dir, &name)?;
        return compose::logs(&name, &plan, &env, tail, follow);
    }
    let target = Target::new(&runtime, &name);
    let mut missing = true;
    for path in log::paths(&target.dir) {
        missing &= crate::safe_fs::inspect(&path)?.is_none();
    }
    if catalog.owner(&name) == Some(name.as_str()) {
        let mut servers = plan::project_servers(&catalog, &dir, &name)?;
        servers.retain(|server| *server != name);
        // Without its own settings, the project's log is a leftover unless that server still runs.
        if !servers.is_empty()
            && (missing || plan::implicit(&catalog, &dir, &name)? && !target.held()?)
        {
            return Err(Error::config(format!(
                "{name}: 로그를 볼 서버를 지정하세요.\n  dev logs {}",
                servers.join("\n  dev logs ")
            )));
        }
    }
    let mut out = io::stdout().lock();
    log::show(&target.dir, tail, follow, &mut out, || {
        target.held().map_err(|e| io::Error::other(e.message))
    })
    .map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Error::run(format!("{name}: 저장된 로그가 없습니다.")),
        _ => Error::run(format!("{name}: 로그를 표시할 수 없습니다: {e}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_stay_masked_across_log_files() {
        let temp = tempfile::tempdir().unwrap();
        let mut log = log::Log::open(temp.path(), 1000).unwrap();
        let secret = b"fixture-secret-value".to_vec();
        let line = |i: usize, value: &str| format!("{i:03} {}{value}\n", ".".repeat(i % 23));
        let input: String = (0..300).map(|i| line(i, "fixture-secret-value")).collect();
        copy_masked(input.as_bytes(), &[secret], |l| log.write(l));
        let files = log::paths(temp.path()).map(|p| fs::read_to_string(p).unwrap());
        let kept = files.concat();
        let count = kept.lines().count();
        let expected: String = (300 - count..300).map(|i| line(i, "********")).collect();
        assert_eq!(kept, expected);
        assert!(files.iter().all(|f| !f.is_empty()));
    }

    #[test]
    fn columns_align_with_hangul_names() {
        let rows = [
            ["프로젝트", "상태", "진단"],
            ["한글 앱", "running", ""],
            ["  └ a-long-server", "failed", "서버 종료"],
        ]
        .map(|row| row.map(str::to_owned));
        assert_eq!(
            aligned(&rows),
            "프로젝트           상태     진단\n\
             한글 앱            running\n\
             \x20 └ a-long-server  failed   서버 종료\n"
        );
    }
}
