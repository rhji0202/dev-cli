use crate::platform;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

pub fn command(git: &Path, path: &Path) -> Command {
    let mut cmd = Command::new(git);
    for name in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_SHALLOW_FILE",
        "GIT_CEILING_DIRECTORIES",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(path);
    cmd
}

pub fn root(git: &Path, path: &Path) -> std::result::Result<String, String> {
    let output = platform::probe(command(git, path).args(["rev-parse", "--show-toplevel"]))
        .map_err(|e| format!("{}: Git 최상위 경로 확인 실패 ({e})", path.display()))?;
    let top = fs::canonicalize(&output).map_err(|e| format!("{output}: {e}"))?;
    if top != path {
        return Err(format!(
            "등록 경로 {}와 Git 최상위 경로 {output}가 다릅니다.",
            path.display()
        ));
    }
    Ok(output)
}
