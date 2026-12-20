// A running supervisor owns the containment boundary. CLI clients never signal a stored PID.
use std::{
    io,
    process::{Child, Command},
};
#[cfg(windows)]
mod os {
    use super::*;
    use std::{
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HANDLE_FLAG_INHERIT,
            INVALID_HANDLE_VALUE, SetHandleInformation,
        },
        System::{
            Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            JobObjects::*,
            SystemServices::JOB_OBJECT_QUERY,
            Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS,
                GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    };

    fn wide(id: &str) -> Vec<u16> {
        format!("Local\\dev-cli-{}", id)
            .encode_utf16()
            .chain(Some(0))
            .collect()
    }
    fn own(raw: HANDLE) -> io::Result<OwnedHandle> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
        }
    }
    pub fn spawn(cmd: &mut Command) -> io::Result<Child> {
        // Redirecting the child's stdio alone still passes inheritable copies of the
        // caller's pipe handles. A pipeline collecting "dev up" would never see EOF.
        for stdio in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let handle = unsafe { GetStdHandle(stdio) };
            if !handle.is_null()
                && handle != INVALID_HANDLE_VALUE
                && unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        // Leave the caller's job when it allows: agent, IDE and CI shells often kill theirs on exit.
        let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
        match cmd
            .creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB)
            .spawn()
        {
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
                cmd.creation_flags(flags).spawn()
            }
            result => result,
        }
    }
    pub struct Tree(OwnedHandle);
    impl Tree {
        pub fn enter(id: &str) -> io::Result<Self> {
            let raw = unsafe { CreateJobObjectW(ptr::null(), wide(id).as_ptr()) };
            let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            let job = own(raw)?;
            if existed {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // Assign ourselves before spawning any project code. Children inherit membership,
            // but never the job handle or permission to break away.
            if unsafe {
                SetInformationJobObject(
                    raw,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                )
            } == 0
                || unsafe { AssignProcessToJobObject(raw, GetCurrentProcess()) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(job))
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            unsafe {
                TerminateJobObject(self.0.as_raw_handle(), 0);
            }
        }
    }
    pub fn contains(id: &str, _leader: u32, pid: u32) -> bool {
        let Ok(job) = own(unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, wide(id).as_ptr()) }) else {
            return false;
        };
        let Ok(process) = own(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
        else {
            return false;
        };
        let mut found = 0;
        unsafe {
            IsProcessInJob(process.as_raw_handle(), job.as_raw_handle(), &mut found) != 0
                && found != 0
        }
    }
    pub fn process_name(pid: u32) -> String {
        let Ok(process) = own(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
        else {
            return "?".into();
        };
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len)
        } != 0
        {
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            if let Some(name) = std::path::Path::new(&path).file_name() {
                return name.to_string_lossy().into_owned();
            }
        }
        "?".into()
    }
}
#[cfg(unix)]
mod os {
    use super::*;
    pub fn spawn(cmd: &mut Command) -> io::Result<Child> {
        cmd.spawn()
    }
    pub struct Tree;
    impl Tree {
        pub fn enter(_: &str) -> io::Result<Self> {
            if unsafe { libc::setsid() } < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(Self)
            }
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            lineage::terminate(std::process::id());
            // Our own new session's process group cannot be recycled while we are in it.
            unsafe {
                libc::kill(0, libc::SIGKILL);
            }
        }
    }
    pub fn contains(_: &str, leader: u32, pid: u32) -> bool {
        i32::try_from(pid)
            .is_ok_and(|pid| pid > 0 && unsafe { libc::getpgid(pid) } as u32 == leader)
            || lineage::descends(leader, pid)
    }
    // Spawners such as `setsid` move descendants out of our group, so macOS follows parent links.
    // A descendant whose parent exited before teardown is adopted by launchd and is not found.
    #[cfg(target_os = "macos")]
    mod lineage {
        use std::{collections::BTreeSet, mem::MaybeUninit};

        fn parent(pid: i32) -> Option<i32> {
            let mut info = MaybeUninit::<libc::proc_bsdshortinfo>::zeroed();
            let size = size_of::<libc::proc_bsdshortinfo>() as i32;
            let read = unsafe {
                libc::proc_pidinfo(
                    pid,
                    libc::PROC_PIDT_SHORTBSDINFO,
                    0,
                    info.as_mut_ptr().cast(),
                    size,
                )
            };
            (read == size).then(|| unsafe { info.assume_init() }.pbsi_ppid as i32)
        }
        pub fn descends(root: u32, pid: u32) -> bool {
            let (Ok(root), Ok(mut pid)) = (i32::try_from(root), i32::try_from(pid)) else {
                return false;
            };
            for _ in 0..256 {
                match parent(pid) {
                    Some(p) if p == root => return true,
                    Some(p) if p > 1 => pid = p,
                    _ => return false,
                }
            }
            false
        }
        fn descendants(root: i32) -> BTreeSet<i32> {
            let mut pids = vec![0i32; 4096];
            loop {
                let bytes = (pids.len() * size_of::<i32>()) as i32;
                let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
                let Ok(count) = usize::try_from(count) else {
                    return BTreeSet::new();
                };
                if count < pids.len() {
                    pids.truncate(count);
                    break;
                }
                pids.resize(pids.len() * 2, 0);
            }
            let links: Vec<_> = pids
                .into_iter()
                .filter_map(|pid| Some((pid, parent(pid)?)))
                .collect();
            let mut found = BTreeSet::new();
            let mut frontier = vec![root];
            while let Some(next) = frontier.pop() {
                for &(pid, parent) in &links {
                    if parent == next && pid != root && found.insert(pid) {
                        frontier.push(pid);
                    }
                }
            }
            found
        }
        pub fn terminate(root: u32) {
            let Ok(root) = i32::try_from(root) else {
                return;
            };
            // A stopped process can neither fork nor exit, so its children keep their parent link.
            let mut stopped = BTreeSet::new();
            for _ in 0..64 {
                let fresh: Vec<_> = descendants(root).difference(&stopped).copied().collect();
                if fresh.is_empty() {
                    break;
                }
                for pid in fresh {
                    unsafe { libc::kill(pid, libc::SIGSTOP) };
                    stopped.insert(pid);
                }
            }
            // A PID recycled by an unrelated process between listing and stopping is resumed.
            let tree = descendants(root);
            for pid in stopped {
                let signal = if tree.contains(&pid) {
                    libc::SIGKILL
                } else {
                    libc::SIGCONT
                };
                unsafe { libc::kill(pid, signal) };
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    mod lineage {
        pub fn descends(_: u32, _: u32) -> bool {
            false
        }
        pub fn terminate(_: u32) {}
    }
    pub fn group_remains(pid: u32) -> bool {
        let Ok(group) = i32::try_from(pid) else {
            return true;
        };
        group > 1
            && (unsafe { libc::kill(-group, 0) } == 0
                || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH))
    }
}
pub(super) use os::*;
