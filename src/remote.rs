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
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    cmd.current_dir(cwd)
        .env("HOME", cwd)
        .env("USERPROFILE", cwd)
        .env("XDG_CONFIG_HOME", null)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "http.followRedirects=false",
        ])
        .arg("-c")
        .arg(format!("core.hooksPath={null}"))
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
pub fn clone_into(url: &str, mirror: Option<&Path>, stage: &Path) -> Result<PathBuf> {
    let program = git()?;
    let src = source(url, mirror)?;
    let protocol = if src.is_some() { "file" } else { "https" };
    let dest = stage.join("repo");
    let mut cmd = command(&program, stage);
    cmd.env("GIT_ALLOW_PROTOCOL", protocol)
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
    platform::capture(&mut cmd, Duration::from_secs(600), 0).map_err(|_| {
        Error::run("Git 복제 실패. 주소, 접근 권한, 네트워크 또는 미러를 확인하세요.")
    })?;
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
