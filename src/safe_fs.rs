use crate::{Error, Result, init::link};
use std::{
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

pub fn error(e: io::Error) -> Error {
    Error::run(e.to_string())
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() || path.components().any(|c| c == Component::ParentDir) {
        return Err(Error::config(
            "빈 경로와 상위 폴더 이동은 사용할 수 없습니다.",
        ));
    }
    std::path::absolute(path).map_err(error)
}

pub fn segment_safe(s: &str) -> bool {
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !s.is_empty()
        && !s.ends_with(['.', ' '])
        && !s.contains([':', '<', '>', '"', '|', '?', '*', '\\', '/'])
        && !s.chars().any(char::is_control)
        && !matches!(
            stem.as_str(),
            "CON" | "CONIN$" | "CONOUT$" | "PRN" | "AUX" | "NUL"
        )
        && !["LPT", "COM"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
        })
}

pub fn protected_component(s: &str) -> bool {
    s.eq_ignore_ascii_case(".git")
        || s.contains('~')
            && s.split('~')
                .skip(1)
                .any(|n| n.starts_with(|c: char| c.is_ascii_digit()))
}

pub fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if link(&m) => Err(Error::run(format!(
            "연결 경로를 사용할 수 없습니다: {}",
            path.display()
        ))),
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(e)),
    }
}

// Check each ancestor, including dangling links and Windows junctions, before accessing a child.
pub fn inspect(path: &Path) -> Result<Option<fs::Metadata>> {
    if !path.is_absolute() {
        return Err(Error::config("절대 경로가 필요합니다."));
    }
    #[cfg(windows)]
    if let Some(Component::Prefix(p)) = path.components().next()
        && !matches!(
            p.kind(),
            std::path::Prefix::Disk(_)
                | std::path::Prefix::UNC(_, _)
                | std::path::Prefix::VerbatimDisk(_)
        )
    {
        return Err(Error::config("지원하지 않는 Windows 장치 경로입니다."));
    }
    let mut last = None;
    for p in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if p.components().next_back() == Some(Component::ParentDir)
            || p.file_name()
                .is_some_and(|s| !s.to_str().is_some_and(segment_safe))
        {
            return Err(Error::config("이식할 수 없는 파일 경로입니다."));
        }
        last = metadata(p)?;
        if p != path && last.as_ref().is_some_and(|m| !m.is_dir()) {
            return Err(Error::run("상위 경로에 파일이 있습니다."));
        }
    }
    Ok(last)
}

pub fn directory(path: &Path, apply: bool) -> Result<()> {
    if let Some(meta) = inspect(path)? {
        return if meta.is_dir() {
            Ok(())
        } else {
            Err(Error::run("디렉터리에 같은 이름의 파일이 있습니다."))
        };
    }
    if apply {
        let parent = path
            .parent()
            .ok_or_else(|| Error::run("상위 폴더가 없습니다."))?;
        directory(parent, true)?;
        match fs::create_dir(path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => directory(path, false)?,
            r => r.map_err(error)?,
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn owner_only(path: &Path) -> Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SetFileSecurityW,
        },
    };
    let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let sddl: Vec<_> = "D:P(A;;FA;;;OW)(A;;FA;;;SY)"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = ptr::null_mut();
    // Set a protected DACL on the empty, exclusively staged file before writing.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(error(io::Error::last_os_error()));
        }
        let result = SetFileSecurityW(
            name.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        );
        let failure = (result == 0).then(io::Error::last_os_error);
        LocalFree(descriptor);
        if let Some(e) = failure {
            return Err(error(e));
        }
    }
    Ok(())
}

pub fn create_file(path: &Path, text: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::run("설정 파일의 폴더가 필요합니다."))?;
    directory(parent, true)?;
    inspect(path)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
    #[cfg(windows)]
    owner_only(tmp.path())?;
    tmp.write_all(text.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(error)?;
    tmp.persist_noclobber(path).map_err(|e| error(e.error))?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(error)?;
    Ok(())
}

pub fn config(dir: &Path) -> Result<()> {
    for name in [
        "projects.toml",
        "local.toml",
        ".dev-cli.lock",
        ".dev-cli-transaction.json",
    ] {
        if inspect(&dir.join(name))?.is_some_and(|m| !m.is_file()) {
            return Err(Error::run("일반 설정 파일이 필요합니다."));
        }
    }
    Ok(())
}

pub fn local_path(path: &Path) -> Result<()> {
    #[cfg(windows)]
    if let Some(Component::Prefix(prefix)) = path.components().next()
        && !matches!(
            prefix.kind(),
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        )
    {
        return Err(Error::config("로컬 드라이브 경로가 필요합니다."));
    }
    if path.to_string_lossy().starts_with("//")
        || path.to_string_lossy().starts_with(r"\\") && !path.to_string_lossy().starts_with(r"\\?\")
    {
        return Err(Error::config(
            "저장소 작업에는 장치의 로컬 경로가 필요합니다.",
        ));
    }
    Ok(())
}

pub fn key(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| {
            c.as_os_str()
                .to_string_lossy()
                .to_lowercase()
                .trim_start_matches(r"\\?\")
                .to_owned()
        })
        .collect()
}
pub fn under(path: &Path, parent: &Path) -> bool {
    key(path).starts_with(&key(parent))
}

pub fn outside_repo(path: &Path) -> Result<()> {
    for p in path.ancestors() {
        if p.file_name()
            .is_some_and(|n| protected_component(&n.to_string_lossy()))
            || metadata(&p.join(".git"))?.is_some()
            || (p.join("HEAD").is_file() && p.join("objects").is_dir())
        {
            return Err(Error::run("기존 저장소 내부의 쓰기를 중단했습니다."));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn move_new(src: &Path, dst: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let from = wide(src);
    let to = wide(dst);
    // Both buffers are NUL terminated and live through the call. MoveFileW
    // fails if the destination exists, including an empty directory.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(error(std::io::Error::last_os_error()));
    }
    Ok(())
}
#[cfg(unix)]
pub fn move_new(src: &Path, dst: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, src, CWD, dst, RenameFlags::NOREPLACE).map_err(|e| error(e.into()))
}
