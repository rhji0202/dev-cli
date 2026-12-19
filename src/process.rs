use std::{
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
type Probe<T> = std::result::Result<T, String>;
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
