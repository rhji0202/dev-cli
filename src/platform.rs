use crate::catalog::Kind;
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(4);
type Probe<T> = std::result::Result<T, String>;

pub fn bounded<T: Send + 'static>(f: impl FnOnce() -> Probe<T> + Send + 'static) -> Probe<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(TIMEOUT)
        .map_err(|_| "조회 제한 시간(4초) 초과".to_owned())?
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(windows)]
    {
        path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["exe", "com", "cmd", "bat"]
                .iter()
                .any(|s| e.eq_ignore_ascii_case(s))
        })
    }
}

fn find_exe(name: &str) -> Probe<PathBuf> {
    let requested = Path::new(name);
    if requested.is_absolute() {
        return executable(requested)
            .then(|| requested.to_owned())
            .ok_or_else(|| format!("실행 파일을 찾을 수 없습니다: {name}"));
    }
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path).filter(|d| d.is_absolute()) {
            let candidate = dir.join(name);
            if executable(&candidate) {
                return Ok(candidate);
            }
            #[cfg(windows)]
            for ext in [".exe", ".com", ".cmd", ".bat"] {
                let candidate = dir.join(format!("{name}{ext}"));
                if executable(&candidate) {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(format!("PATH에서 실행 파일을 찾을 수 없습니다: {name}"))
}

pub fn find_tool(name: &str) -> Probe<PathBuf> {
    let name = name.to_owned();
    bounded(move || find_exe(&name))
}

#[derive(Clone)]
pub struct Editor {
    pub program: PathBuf,
    vscode: bool,
    #[cfg(target_os = "macos")]
    app: Option<PathBuf>,
}

impl Editor {
    pub fn find(name: &str) -> Probe<Self> {
        let name = name.to_owned();
        bounded(move || Self::locate(&name))
    }

    fn locate(name: &str) -> Probe<Self> {
        let requested = Path::new(name);
        let stem = requested
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name);
        let insiders = stem.eq_ignore_ascii_case("code-insiders")
            || stem.eq_ignore_ascii_case("Code - Insiders");
        let vscode = stem.eq_ignore_ascii_case("code") || insiders;
        #[cfg(windows)]
        if vscode {
            let binary = if insiders {
                "Code - Insiders.exe"
            } else {
                "Code.exe"
            };
            let product = if insiders {
                "Microsoft VS Code Insiders"
            } else {
                "Microsoft VS Code"
            };
            let mut candidates = Vec::new();
            if let Ok(path) = find_exe(name) {
                candidates.push(path.clone());
                if let Some(install) = path.parent().and_then(Path::parent) {
                    candidates.push(install.join(binary));
                }
            }
            if !requested.is_absolute() {
                if let Some(dir) = env::var_os("LOCALAPPDATA") {
                    candidates.push(
                        PathBuf::from(dir)
                            .join("Programs")
                            .join(product)
                            .join(binary),
                    );
                }
                for key in ["ProgramFiles", "ProgramFiles(x86)"] {
                    if let Some(dir) = env::var_os(key) {
                        candidates.push(PathBuf::from(dir).join(product).join(binary));
                    }
                }
            }
            if let Some(program) = candidates.into_iter().find(|p| {
                p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && executable(p)
            }) {
                return Ok(Self {
                    program,
                    vscode: true,
                });
            }
        }
        #[cfg(target_os = "macos")]
        {
            let app =
                if requested.is_absolute() && requested.extension().is_some_and(|e| e == "app") {
                    Some(requested.to_owned())
                } else if vscode && !requested.is_absolute() && find_exe(name).is_err() {
                    let bundle = if insiders {
                        "Visual Studio Code - Insiders.app"
                    } else {
                        "Visual Studio Code.app"
                    };
                    [
                        Path::new("/Applications").join(bundle),
                        crate::catalog::home()
                            .ok()
                            .unwrap_or_default()
                            .join("Applications")
                            .join(bundle),
                    ]
                    .into_iter()
                    .find(|p| p.is_dir())
                } else {
                    None
                };
            if let Some(app) = app {
                if !app.is_dir() {
                    return Err(format!("앱을 찾을 수 없습니다: {}", app.display()));
                }
                let vscode = app.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
                    matches!(s, "Visual Studio Code" | "Visual Studio Code - Insiders")
                });
                return Ok(Self {
                    program: PathBuf::from("/usr/bin/open"),
                    vscode,
                    app: Some(app),
                });
            }
        }
        let program = find_exe(name)?;
        #[cfg(windows)]
        if program
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        {
            return Err(format!(
                "편집기의 .exe 경로를 지정하세요: {}",
                program.display()
            ));
        }
        Ok(Self {
            program,
            vscode,
            #[cfg(target_os = "macos")]
            app: None,
        })
    }

    pub fn supports(&self, kind: Kind) -> Probe<()> {
        if kind == Kind::Workspace && !self.vscode {
            return Err(".code-workspace에는 VS Code 편집기(code)가 필요합니다.".to_owned());
        }
        Ok(())
    }

    pub fn version(&self) -> Probe<String> {
        #[cfg(windows)]
        if self.vscode {
            let install = self.program.parent().unwrap();
            // The bundled CLI tracks the active version even during a VS Code update.
            let insiders = self
                .program
                .file_stem()
                .is_some_and(|s| s.to_string_lossy().to_lowercase().contains("insiders"));
            let shim = install.join("bin").join(if insiders {
                "code-insiders.cmd"
            } else {
                "code.cmd"
            });
            if shim.is_file() {
                return tool_version(&shim);
            }
            let cli = install.join("resources/app/out/cli.js");
            if cli.is_file() {
                return probe(
                    Command::new(&self.program)
                        .env("ELECTRON_RUN_AS_NODE", "1")
                        .arg(cli)
                        .arg("--version"),
                );
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(app) = &self.app {
            return probe(
                Command::new("/usr/libexec/PlistBuddy")
                    .args(["-c", "Print CFBundleShortVersionString"])
                    .arg(app.join("Contents/Info.plist")),
            );
        }
        tool_version(&self.program)
    }

    pub fn open(&self, path: &Path, dry: bool) -> Probe<()> {
        let mut cmd = Command::new(&self.program);
        #[cfg(target_os = "macos")]
        if let Some(app) = &self.app {
            cmd.arg("-a").arg(app);
        }
        cmd.arg(path);
        if dry {
            println!("프로그램: {}", self.program.display());
            for arg in cmd.get_args() {
                println!("인자: {}", Path::new(arg).display());
            }
            return Ok(());
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.program.display()))?;
        // The VS Code launcher (and macOS open) acknowledges the request and exits.
        // Native GUI processes can live for the entire editing session.
        #[cfg(target_os = "macos")]
        let launcher = self.app.is_some() || self.vscode;
        #[cfg(not(target_os = "macos"))]
        let launcher = false;
        let status = if launcher {
            Some(child.wait().map_err(|e| e.to_string())?)
        } else {
            child.try_wait().map_err(|e| e.to_string())?
        };
        if let Some(status) = status
            && !status.success()
        {
            return Err(format!("편집기 실행 실패: {status}"));
        }
        println!("열기 요청: {}", path.display());
        Ok(())
    }
}

pub fn tool_version(path: &Path) -> Probe<String> {
    probe(Command::new(path).arg("--version"))
}

pub fn probe(cmd: &mut Command) -> Probe<String> {
    let bytes = capture(cmd, TIMEOUT, 65536)?;
    Ok(String::from_utf8_lossy(&bytes)
        .trim_end_matches(['\r', '\n'])
        .to_owned())
}

pub fn capture(cmd: &mut Command, timeout: Duration, limit: usize) -> Probe<Vec<u8>> {
    let (status, bytes) = capture_status(cmd, timeout, limit)?;
    if status.success() {
        Ok(bytes)
    } else {
        Err(format!("명령 종료 {status}"))
    }
}

pub fn capture_status(
    cmd: &mut Command,
    timeout: Duration,
    limit: usize,
) -> Probe<(std::process::ExitStatus, Vec<u8>)> {
    capture_streams(cmd, timeout, limit, 0).map(|out| (out.status, out.stdout))
}

pub struct Captured {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn drain(mut pipe: impl Read + Send + 'static, limit: usize) -> mpsc::Receiver<Probe<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut buf = [0; 8192];
        let result = loop {
            match pipe.read(&mut buf) {
                Ok(0) => break Ok(bytes),
                Ok(n) => bytes.extend_from_slice(&buf[..n.min(limit - bytes.len())]),
                Err(e) => break Err(e.to_string()),
            }
        };
        let _ = tx.send(result);
    });
    rx
}

pub fn capture_streams(
    cmd: &mut Command,
    timeout: Duration,
    limit: usize,
    err_limit: usize,
) -> Probe<Captured> {
    let deadline = Instant::now() + timeout;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if err_limit > 0 {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = drain(child.stdout.take().unwrap(), limit);
    let stderr = child.stderr.take().map(|s| drain(s, err_limit));
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // The child owns the handle for the duration of this wait.
        unsafe {
            WaitForSingleObject(
                child.as_raw_handle(),
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(u128::from(u32::MAX - 1)) as u32,
            )
        };
    }
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("실행 제한 시간({}초) 초과", timeout.as_secs()));
            }
            None => thread::sleep(Duration::from_millis(15)),
        }
    };
    let receive = |rx: mpsc::Receiver<Probe<Vec<u8>>>| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| format!("출력 제한 시간({}초) 초과", timeout.as_secs()))?
    };
    Ok(Captured {
        status,
        stdout: receive(stdout)?,
        stderr: stderr.map(receive).transpose()?.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_version_process_is_stopped() {
        const CHILD_FLAG: &str = "DEV_CLI_TEST_SLOW_PROCESS";
        if env::var_os(CHILD_FLAG).is_some() {
            thread::sleep(Duration::from_secs(60));
            return;
        }
        let command = env::current_exe().unwrap();
        let start = Instant::now();
        let error = probe(Command::new(command).env(CHILD_FLAG, "1").args([
            "--exact",
            "platform::tests::slow_version_process_is_stopped",
        ]))
        .unwrap_err();
        assert!(error.contains("제한 시간"));
        assert!(start.elapsed() < Duration::from_secs(15));
    }
}
