// Git double for HTTPS clones. Everything except clone runs the real Git named in `real`.
// A clone records what Git would use for the address, then copies `source` or fails.
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{self, Command, Stdio},
};

fn main() {
    let exe = env::current_exe().unwrap();
    let dir = exe.parent().unwrap();
    let real = fs::read_to_string(dir.join("real")).unwrap();
    let args: Vec<_> = env::args().skip(1).collect();
    let Some(at) = args.iter().position(|a| a == "clone") else {
        let status = Command::new(real).args(&args).status().unwrap();
        process::exit(status.code().unwrap_or(1));
    };
    assert_eq!(env::var("GIT_ALLOW_PROTOCOL").as_deref(), Ok("https"));
    assert_eq!(env::var("GIT_TERMINAL_PROMPT").as_deref(), Ok("0"));
    assert!(!args.iter().any(|a| a.contains("secret-sentinel")));
    let config = Command::new(&real)
        .args(&args[..at])
        .args(["config", "--list"])
        .output()
        .unwrap();
    fs::write(dir.join("config"), config.stdout).unwrap();
    let mut fill = Command::new(&real)
        .args(&args[..at])
        .args(["credential", "fill"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    fill.stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=github.com\n\n")
        .unwrap();
    fs::write(dir.join("filled"), fill.wait_with_output().unwrap().stdout).unwrap();
    let Ok(source) = fs::read_to_string(dir.join("source")) else {
        eprintln!("fatal: Authentication failed for 'https://user:secret-sentinel@github.com/'");
        process::exit(128);
    };
    let status = Command::new(real)
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args(["clone", "-q", "--"])
        .arg(source)
        .arg(Path::new(args.last().unwrap()))
        .status()
        .unwrap();
    process::exit(status.code().unwrap_or(1));
}
