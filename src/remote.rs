use crate::{Error, Result, platform, safe_fs};
use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

// Only accept a DNS host and literal repository path segments. No URL decoding,
// userinfo, fragments, query strings, helper syntax or local transports.
pub fn https(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let label = |s: &str| {
        !s.is_empty()
            && s.len() <= 63
            && !s.starts_with('-')
            && !s.ends_with('-')
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if url.len() > 2048
        || host.len() > 253
        || !host.contains('.')
        || !host.split('.').all(label)
        || !path.contains('/')
    {
        return None;
    }
    for part in path.split('/') {
        if !safe_fs::segment_safe(part)
            || safe_fs::protected_component(part)
            || part.starts_with(['-', '.'])
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        {
            return None;
        }
    }
    Some(rest)
}

// Userinfo is dropped, never stored. SSH is mapped only for hosts whose HTTPS path is identical.
fn portable_origin(raw: &str) -> Option<String> {
    let (host, path) = if let Some(rest) = raw.strip_prefix("https://") {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        (host, path)
    } else {
        let (host, path) = match raw.strip_prefix("git@") {
            Some(rest) => rest.split_once(':')?,
            None => raw.strip_prefix("ssh://git@")?.split_once('/')?,
        };
        ["github.com", "gitlab.com", "bitbucket.org"]
            .iter()
            .any(|h| host.eq_ignore_ascii_case(h))
            .then_some((host, path))?
    };
    let url = format!("https://{host}/{}", path.trim_end_matches('/'));
    https(&url)?;
    Some(url)
}

/// HTTPS clone address of a local checkout. The error is a reason that never contains the raw origin.
pub fn discover(path: &Path) -> std::result::Result<String, String> {
    let actual = fs::canonicalize(path).map_err(|e| e.to_string())?;
    // Git cannot resolve relative worktree pointers below a verbatim path.
    let actual = match actual.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) => PathBuf::from(s),
        None => actual,
    };
    let raw = git()
        .and_then(|program| origin(&actual, &program))
        .map_err(|e| e.message)?
        .ok_or("origin이 없습니다.")?;
    portable_origin(&raw).ok_or_else(|| "지원하지 않는 origin 주소입니다.".into())
}

pub fn git() -> Result<PathBuf> {
    let p = platform::find_tool("git").map_err(Error::run)?;
    #[cfg(windows)]
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return Err(Error::run("git.exe가 필요합니다."));
    }
    Ok(p)
}

pub(crate) fn command(program: &Path, cwd: &Path) -> Command {
    let mut cmd = isolated(program, cwd);
    cmd.args(["-c", "credential.helper="]);
    cmd
}

// Only credential.* leaves the user's system and global configuration. Hooks, templates,
// URL rewriting, redirects and terminal prompts stay blocked as in `command`.
fn authenticated(program: &Path, cwd: &Path) -> Result<Command> {
    let failure =
        || Error::run("Git 인증 설정을 읽을 수 없습니다. git config --global --list로 확인하세요.");
    let mut read = crate::git::command(program, cwd);
    read.env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .args(["config", "--null", "--get-regexp", r"^credential\."]);
    let (status, data) = platform::capture_status(&mut read, Duration::from_secs(10), 65536)
        .map_err(|_| failure())?;
    if !(status.success() || status.code() == Some(1) && data.is_empty()) || data.len() >= 65536 {
        return Err(failure());
    }
    let text = String::from_utf8(data).map_err(|_| failure())?;

    let mut cmd = isolated(program, cwd);
    // Credential helpers find their own stores and settings through these.
    for name in [
        "HOME",
        "USERPROFILE",
        "XDG_CONFIG_HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "HOMEDRIVE",
        "HOMEPATH",
        "ProgramData",
        "ProgramFiles",
        "USERNAME",
        "USER",
        "LOGNAME",
        "GH_CONFIG_DIR",
        "GH_TOKEN",
        "GITHUB_TOKEN",
    ] {
        match env::var_os(name) {
            Some(v) => cmd.env(name, v),
            None => cmd.env_remove(name),
        };
    }
    cmd.envs(env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("GCM_")));
    // The environment keeps inline helper commands out of the process arguments. The empty
    // helper first drops any built into Git, because the list already contains them.
    let mut count = 0;
    let entries = text.split_terminator('\0').map(|entry| {
        // A key without a value is Git's shorthand for true.
        entry.split_once('\n').unwrap_or((entry, "true"))
    });
    for (key, value) in std::iter::once(("credential.helper", "")).chain(entries) {
        cmd.env(format!("GIT_CONFIG_KEY_{count}"), key)
            .env(format!("GIT_CONFIG_VALUE_{count}"), value);
        count += 1;
    }
    // The real home would otherwise bring the user's global attributes back.
    cmd.env("GIT_CONFIG_COUNT", count.to_string())
        .arg("-c")
        .arg(format!("core.attributesFile={NULL}"));
    Ok(cmd)
}

const NULL: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

fn isolated(program: &Path, cwd: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for name in [
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "SystemDrive",
        "PATHEXT",
        "LANG",
    ] {
        if let Some(v) = env::var_os(name) {
            cmd.env(name, v);
        }
    }
    if let Some(path) = env::var_os("PATH")
        && let Ok(path) = env::join_paths(env::split_paths(&path).filter(|p| p.is_absolute()))
    {
        cmd.env("PATH", path);
    }
    cmd.current_dir(cwd)
        .env("HOME", cwd)
        .env("USERPROFILE", cwd)
        .env("XDG_CONFIG_HOME", NULL)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", NULL)
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "http.followRedirects=false",
        ])
        .arg("-c")
        .arg(format!("core.hooksPath={NULL}"))
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

fn git_pointer(path: &Path) -> Result<String> {
    if !safe_fs::inspect(path)?.is_some_and(|m| m.is_file() && m.len() <= 8192) {
        return Err(Error::run("Git 경로 파일을 확인할 수 없습니다."));
    }
    fs::read_to_string(path)
        .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(safe_fs::error)
}

// Resolve the common config without following includes, environment overrides or
// repository-controlled commands. Linked worktrees must point back to this checkout.
pub fn repo_config(path: &Path) -> Result<Option<PathBuf>> {
    safe_fs::local_path(path)?;
    if !safe_fs::inspect(path)?.is_some_and(|m| m.is_dir()) {
        return Ok(None);
    }
    let marker = path.join(".git");
    let Some(m) = safe_fs::inspect(&marker)? else {
        return Ok(None);
    };
    let common = if m.is_dir() {
        marker.clone()
    } else {
        let pointer = git_pointer(&marker)?;
        let Some(raw) = pointer.strip_prefix("gitdir: ") else {
            return Ok(None);
        };
        let admin = path.join(raw);
        safe_fs::local_path(&admin)?;
        if !safe_fs::inspect(&admin)?.is_some_and(|m| m.is_dir()) {
            return Ok(None);
        }
        let Some(worktrees) = admin
            .parent()
            .filter(|p| p.file_name().is_some_and(|n| n == "worktrees"))
        else {
            return Ok(None);
        };
        if git_pointer(&admin.join("commondir"))?.replace('\\', "/") != "../.." {
            return Ok(None);
        }
        let backlink = admin.join(git_pointer(&admin.join("gitdir"))?);
        safe_fs::local_path(&backlink)?;
        if safe_fs::inspect(&backlink)?.is_none()
            || fs::canonicalize(backlink).map_err(safe_fs::error)?
                != fs::canonicalize(&marker).map_err(safe_fs::error)?
        {
            return Ok(None);
        }
        worktrees
            .parent()
            .ok_or_else(|| Error::run("작업 트리의 공통 폴더가 없습니다."))?
            .to_owned()
    };
    let config = common.join("config");
    if safe_fs::inspect(&common.join("HEAD"))?.is_some_and(|m| m.is_file())
        && safe_fs::inspect(&common.join("objects"))?.is_some_and(|m| m.is_dir())
        && safe_fs::inspect(&config)?.is_some_and(|m| m.is_file())
    {
        Ok(Some(config))
    } else {
        Ok(None)
    }
}

// Keep the raw value in memory only. Callers must validate it before display.
pub(crate) fn origin(path: &Path, program: &Path) -> Result<Option<String>> {
    let Some(config) = repo_config(path)? else {
        return Ok(None);
    };
    let mut cmd = command(
        program,
        program
            .parent()
            .ok_or_else(|| Error::run("Git 실행 경로 오류"))?,
    );
    cmd.args(["config", "--no-includes", "--file"])
        .arg(config)
        .args(["--null", "--get-all", "remote.origin.url"]);
    let failure = || Error::run("로컬 Git origin 조회에 실패했습니다.");
    let (status, data) =
        platform::capture_status(&mut cmd, Duration::from_secs(4), 8192).map_err(|_| failure())?;
    if status.code() == Some(1) && data.is_empty() {
        return Ok(None);
    }
    if !status.success() {
        return Err(failure());
    }
    let value = (data.len() < 8192)
        .then_some(data.as_slice())
        .and_then(|s| s.strip_suffix(&[0]))
        .and_then(|s| std::str::from_utf8(s).ok());
    // A present but malformed/oversized value is distinct from a missing origin.
    Ok(Some(value.unwrap_or_default().to_owned()))
}

pub fn source(url: &str, mirror: Option<&Path>) -> Result<Option<PathBuf>> {
    let relative = https(url).ok_or_else(|| Error::config("지원하지 않는 remote입니다."))?;
    mirror
        .map(|dir| {
            let dir = safe_fs::absolute(dir)?;
            safe_fs::local_path(&dir)?;
            let p = dir.join(relative);
            if !safe_fs::inspect(&p)?.is_some_and(|m| m.is_dir()) {
                return Err(Error::run("지정한 미러에 저장소가 없습니다."));
            }
            Ok(p)
        })
        .transpose()
}
// Git diagnostics can contain credentials, so only a fixed explanation is returned.
fn clone_failure(url: &str, stderr: &[u8]) -> Error {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| text.contains(n));
    let host = https(url)
        .and_then(|s| s.split_once('/'))
        .map_or("", |(host, _)| host);
    Error::run(
        if has(&[
            "authentication failed",
            "could not read username",
            "could not read password",
            "terminal prompts disabled",
            "error: 401",
        ]) {
            format!(
                "Git 복제 실패: {host} 인증이 없거나 거부되었습니다. git ls-remote {url} 명령으로 로그인한 뒤 다시 실행하세요."
            )
        } else if has(&["not found", "error: 403", "error: 404"]) {
            format!(
                "Git 복제 실패: 저장소가 없거나 {host}에 로그인한 계정에 접근 권한이 없습니다. 주소와 계정을 확인하고 git ls-remote {url} 명령이 성공하면 다시 실행하세요."
            )
        } else if has(&["unable to access"]) && !has(&["returned error"]) {
            format!(
                "Git 복제 실패: {host}에 연결할 수 없습니다. 네트워크를 확인한 뒤 다시 실행하세요."
            )
        } else {
            "Git 복제 실패. 주소, 접근 권한, 네트워크 또는 미러를 확인하세요.".into()
        },
    )
}

pub fn clone_into(url: &str, mirror: Option<&Path>, stage: &Path) -> Result<PathBuf> {
    let program = git()?;
    let src = source(url, mirror)?;
    let dest = stage.join("repo");
    let (protocol, mut cmd) = if src.is_some() {
        ("file", command(&program, stage))
    } else {
        ("https", authenticated(&program, stage)?)
    };
    // Untranslated diagnostics are needed to recognize the cause of a failure.
    cmd.env("GIT_ALLOW_PROTOCOL", protocol)
        .env("LC_ALL", "C")
        .args([
            "clone",
            "--no-local",
            "--no-recurse-submodules",
            "--template=",
            "--",
        ])
        .arg(
            src.as_deref()
                .map(Path::as_os_str)
                .unwrap_or(OsStr::new(url)),
        )
        .arg(&dest);
    let out = platform::capture_streams(&mut cmd, Duration::from_secs(600), 0, 65536)
        .map_err(|e| Error::run(format!("Git 복제 실패: {e}")))?;
    if !out.status.success() {
        return Err(clone_failure(url, &out.stderr));
    }
    if src.is_some() {
        platform::probe(command(&program, &dest).args(["remote", "set-url", "origin", url]))
            .map_err(|_| Error::run("복제한 저장소에 origin을 설정할 수 없습니다."))?;
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clone_failures_explain_the_cause_without_git_output() {
        let url = "https://github.com/example/widget.git";
        for (stderr, expected) in [
            (
                "fatal: Authentication failed for 'https://u:secret@github.com/'",
                "로그인",
            ),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                "로그인",
            ),
            (
                "remote: Repository not found.\nfatal: repository 'secret' not found",
                "접근 권한",
            ),
            (
                "fatal: unable to access 'secret': Could not resolve host: github.com",
                "네트워크",
            ),
            (
                "fatal: unable to access 'secret': The requested URL returned error: 301",
                "미러",
            ),
            ("fatal: secret", "미러"),
        ] {
            let message = clone_failure(url, stderr.as_bytes()).message;
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("secret"), "{message}");
        }
    }
    #[test]
    fn origins_become_https_without_userinfo() {
        const URL: &str = "https://github.com/example/widget.git";
        for raw in [
            URL,
            "https://github.com/example/widget.git/",
            "https://user@github.com/example/widget.git",
            "https://user:secret@github.com/example/widget.git",
            "https://user:s@cret@github.com/example/widget.git",
            "git@github.com:example/widget.git",
            "ssh://git@github.com/example/widget.git",
        ] {
            assert_eq!(portable_origin(raw).as_deref(), Some(URL), "{raw}");
        }
        for raw in [
            "",
            "http://github.com/example/widget.git",
            "https://github.com:8443/example/widget.git",
            "https://github.com/example/widget.git?token=secret",
            "https://user:sec/ret@github.com/example/widget.git",
            "https://a.example/x/y\0https://b.example/x/y",
            "git@work-alias:example/widget.git",
            "git@host.example:example/widget.git",
            "ssh://git@github.com:22/example/widget.git",
            "../widget.git",
            "C:/mirror/widget.git",
            "ext::sh -c secret",
        ] {
            assert_eq!(portable_origin(raw), None, "{raw}");
        }
    }
}
