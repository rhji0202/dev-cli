// Standalone native CLI double. The test compiles this for the current host.
use std::{env, fs, io::Write, path::PathBuf, process, thread, time::Duration};

fn main() {
    let dir = PathBuf::from(env::var_os("DEV_FIXTURE").unwrap());
    let args: Vec<_> = env::args().skip(1).collect();
    let exe = env::current_exe().unwrap();
    let tool = exe.file_stem().unwrap().to_str().unwrap();
    if tool == "gh" {
        assert_eq!(env::var("GH_PROMPT_DISABLED").as_deref(), Ok("1"));
        assert_eq!(env::var("GH_HOST").as_deref(), Ok("github.com"));
    } else {
        assert!(args.ends_with(&["--environment".into(), "local".into(), "--json".into()]));
        assert!(env::var_os("ORCA_PAIRING_CODE").is_none());
    }
    let mut log = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("calls"))
        .unwrap();
    writeln!(log, "{tool} {args:?}").unwrap();
    let key = format!("{tool}-{}-{}", args[0], args[1]);
    let read = |ext| fs::read_to_string(dir.join(format!("{key}.{ext}"))).unwrap_or_default();
    if read("code") == "sleep" {
        thread::sleep(Duration::from_secs(40));
    }
    print!("{}", read("out"));
    eprint!("{}", read("err"));
    process::exit(read("code").parse().unwrap_or(0));
}
