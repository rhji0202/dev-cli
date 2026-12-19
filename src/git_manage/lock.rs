// Serialize this CLI's check-and-apply sequences across linked worktrees.
// Native locks disappear on process exit and leave no files in Git metadata.
use std::{io, path::Path};

#[cfg(unix)]
pub(super) type Guard = std::fs::File;

#[cfg(unix)]
pub(super) fn acquire(common: &Path) -> io::Result<Guard> {
    let dir = std::fs::File::open(common)?;
    dir.lock()?;
    Ok(dir)
}

#[cfg(windows)]
pub(super) struct Guard(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Drop for Guard {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        unsafe { windows_sys::Win32::System::Threading::ReleaseMutex(self.0.as_raw_handle()) };
    }
}

#[cfg(windows)]
pub(super) fn acquire(common: &Path) -> io::Result<Guard> {
    use std::{
        hash::{DefaultHasher, Hash, Hasher},
        os::windows::io::{FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{CreateMutexW, INFINITE, WaitForSingleObject},
    };
    let mut hash = DefaultHasher::new();
    crate::safe_fs::key(common).hash(&mut hash);
    let name: Vec<u16> = format!("Local\\dev-cli-git-{:016x}\0", hash.finish())
        .encode_utf16()
        .collect();
    let raw = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    match unsafe { WaitForSingleObject(raw, INFINITE) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Guard(handle)),
        _ => Err(io::Error::last_os_error()),
    }
}
