// server.log and server.log.1, the file before it. The supervisor writes whole lines and
// replaces the file while the server runs; readers may keep either file open.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

/// Size at which server.log is replaced.
pub const LIMIT: u64 = 10 * 1024 * 1024;
// How far output without line breaks may exceed the limit.
const SLACK: u64 = 64 * 1024;
const RETRY: Duration = Duration::from_secs(1);

pub fn paths(dir: &Path) -> [PathBuf; 2] {
    [dir.join("server.log.1"), dir.join("server.log")]
}

pub struct Log {
    dir: PathBuf,
    file: File,
    size: u64,
    limit: u64,
    line_start: bool,
    failed: Option<Instant>,
}

impl Log {
    pub fn open(dir: &Path, limit: u64) -> io::Result<Self> {
        let [_, path] = paths(dir);
        // Files of earlier versions had no limit. The server starts even if this fails.
        if fs::metadata(&path).is_ok_and(|m| m.len() > limit + SLACK) {
            let _ = shorten(dir, limit);
        }
        let file = append(&path)?;
        let size = file.metadata()?.len();
        let mut last = *b"\n";
        if size > 0 {
            let mut file = File::open(&path)?;
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
        }
        Ok(Self {
            dir: dir.to_owned(),
            file,
            size,
            limit,
            line_start: last == *b"\n",
            failed: None,
        })
    }

    /// Separates this run from earlier ones.
    pub fn start(&mut self) {
        let end = if self.line_start { "" } else { "\n" };
        self.write(format!("{end}===== {} 시작 =====\n", now()).as_bytes());
    }

    /// Appends a line, or a part of one that is too long to buffer. A log that cannot be
    /// written or replaced never stops the server.
    pub fn write(&mut self, line: &[u8]) {
        let len = line.len() as u64;
        if self.size > 0
            && self.size + len > self.limit
            && (self.line_start || self.size >= self.limit + SLACK)
            && self.failed.is_none_or(|at| at.elapsed() >= RETRY)
        {
            self.failed = self.replace().is_err().then(Instant::now);
        }
        if self.file.write_all(line).is_ok() {
            self.size += len;
            self.line_start = line.ends_with(b"\n");
        }
    }

    // Until this succeeds, writing goes on in the open file.
    fn replace(&mut self) -> io::Result<()> {
        let [previous, path] = paths(&self.dir);
        match fs::rename(&path, &previous) {
            Ok(()) => (),
            // An earlier attempt moved the file but could not create the next one.
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        self.file = append(&path)?;
        self.size = self.file.metadata()?.len();
        self.line_start = true;
        Ok(())
    }
}

fn append(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.create(true).append(true).open(path)
}

// Keeps the last lines of an oversized file as the previous one. Nothing else writes to it,
// because the caller holds the server's lease.
fn shorten(dir: &Path, limit: u64) -> io::Result<()> {
    let [previous, path] = paths(dir);
    let mut file = File::open(&path)?;
    file.seek(SeekFrom::End(-(limit as i64)))?;
    let mut file = io::BufReader::new(file);
    io::BufRead::skip_until(&mut file, b'\n')?;
    let mut kept = tempfile::NamedTempFile::new_in(dir)?;
    io::copy(&mut file, &mut kept)?;
    drop(file);
    kept.persist(previous).map_err(|e| e.error)?;
    fs::remove_file(path)
}

#[cfg(windows)]
fn now() -> String {
    let mut time = Default::default();
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut time) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}
#[cfg(unix)]
fn now() -> String {
    let time = unsafe {
        let seconds = libc::time(std::ptr::null_mut());
        let mut time = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut time);
        time
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.tm_year + 1900,
        time.tm_mon + 1,
        time.tm_mday,
        time.tm_hour,
        time.tm_min,
        time.tm_sec
    )
}

#[cfg(windows)]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber.into(),
        u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
    ))
}
#[cfg(unix)]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    file.metadata().map(|m| (m.dev(), m.ino()))
}

fn open(path: &Path) -> io::Result<Option<File>> {
    match File::open(path) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Opens the previous and the current file as one consistent pair, oldest first.
fn snapshot(dir: &Path) -> io::Result<Vec<File>> {
    let [previous, path] = paths(dir);
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        let current = open(&path)?;
        let older = open(&previous)?;
        let again = open(&path)?;
        let id = |file: &Option<File>| file.as_ref().map(identity).transpose();
        // The same current file before and after means that no replacement came in between.
        let settled = id(&current)? == id(&again)?;
        if settled && (current.is_some() || older.is_none()) || Instant::now() >= deadline {
            return Ok(older.into_iter().chain(current).collect());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Start of the last `count` lines and how many lines there are from that point.
fn tail_start(file: &mut File, count: usize) -> io::Result<(u64, usize)> {
    let end = file.seek(SeekFrom::End(0))?;
    if count == 0 || end == 0 {
        return Ok((end, 0));
    }
    // Scan backwards in fixed size blocks.
    let mut offset = end;
    let mut found = 0;
    let mut block = [0u8; 8192];
    while offset > 0 {
        let size = offset.min(block.len() as u64) as usize;
        offset -= size as u64;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut block[..size])?;
        for i in (0..size).rev() {
            if block[i] == b'\n' && offset + i as u64 + 1 < end {
                found += 1;
                if found == count {
                    return Ok((offset + i as u64 + 1, count));
                }
            }
        }
    }
    Ok((0, found + 1))
}

/// Files that follow the open one, or none while it is still the current file.
fn newer(dir: &Path, open_file: &File) -> io::Result<Vec<File>> {
    let id = identity(open_file)?;
    let [_, path] = paths(dir);
    match open(&path)? {
        Some(file) if identity(&file)? != id => (),
        _ => return Ok(Vec::new()),
    }
    let mut files = snapshot(dir)?;
    let mut skip = 0;
    for (i, file) in files.iter().enumerate() {
        if identity(file)? == id {
            skip = i + 1;
        }
    }
    Ok(files.split_off(skip))
}

/// Copies the last `tail` lines to `out`, then new ones for as long as `live` says so. Streams
/// bytes, including partial lines.
pub fn show(
    dir: &Path,
    tail: usize,
    follow: bool,
    out: &mut impl Write,
    mut live: impl FnMut() -> io::Result<bool>,
) -> io::Result<()> {
    let mut files = snapshot(dir)?;
    let Some(mut file) = files.pop() else {
        return Err(io::ErrorKind::NotFound.into());
    };
    let (start, found) = tail_start(&mut file, tail)?;
    // Right after a replacement, most of the requested lines are in the previous file.
    if let Some(mut older) = files.pop().filter(|_| found < tail) {
        let (start, _) = tail_start(&mut older, tail - found)?;
        older.seek(SeekFrom::Start(start))?;
        io::copy(&mut older, out)?;
    }
    file.seek(SeekFrom::Start(start))?;
    loop {
        let live = follow && live()?;
        io::copy(&mut file, out)?;
        if follow {
            let newer = newer(dir, &file)?;
            if !newer.is_empty() {
                // The next file exists, so nothing is added to this one any more.
                io::copy(&mut file, out)?;
                for next in newer {
                    file = next;
                    io::copy(&mut file, out)?;
                }
                continue;
            }
        }
        out.flush()?;
        if !live {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const SMALL: u64 = 4096;

    fn read(dir: &Path) -> [String; 2] {
        paths(dir).map(|p| fs::read_to_string(p).unwrap_or_default())
    }
    fn shown(dir: &Path, tail: usize) -> String {
        let mut out = Vec::new();
        show(dir, tail, false, &mut out, || Ok(false)).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn replaces_at_line_ends_and_keeps_two_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut log = Log::open(dir, SMALL).unwrap();
        let line = |i: usize| format!("줄 {i:05} {}\n", "x".repeat(i % 50));
        let mut replaced = 0;
        for i in 0..2000 {
            let before = log.size;
            log.write(line(i).as_bytes());
            if log.size < before {
                replaced += 1;
                // The last lines are complete right after the replacement as well.
                let expected: String = (i - 29..=i).map(line).collect();
                assert_eq!(shown(dir, 30), expected);
            }
        }
        assert!(replaced > 5, "{replaced}");
        let [previous, current] = read(dir);
        assert!(previous.len() as u64 <= SMALL && current.len() as u64 <= SMALL);
        let both = previous + &current;
        let kept = both.lines().count();
        assert_eq!(both, (2000 - kept..2000).map(line).collect::<String>());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
        assert_eq!(shown(dir, usize::MAX), both);
        assert_eq!(shown(dir, 0), "");
    }

    #[test]
    fn output_without_line_breaks_is_still_limited() {
        let temp = tempfile::tempdir().unwrap();
        let mut log = Log::open(temp.path(), SMALL).unwrap();
        for _ in 0..400 {
            log.write(&[b'.'; 1024]);
        }
        for path in paths(temp.path()) {
            assert!(fs::metadata(path).unwrap().len() <= SMALL + SLACK + 1024);
        }
    }

    #[test]
    fn readers_with_open_files_do_not_block_a_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let mut log = Log::open(temp.path(), 10).unwrap();
        log.write(b"first 000\n");
        log.write(b"second 00\n");
        let open: Vec<_> = paths(temp.path())
            .iter()
            .map(|p| File::open(p).unwrap())
            .collect();
        log.write(b"third 000\n");
        assert_eq!(read(temp.path()), ["second 00\n", "third 000\n"]);
        drop(open);
    }

    #[test]
    fn a_failed_replacement_keeps_every_line_and_is_retried() {
        let temp = tempfile::tempdir().unwrap();
        let [previous, path] = paths(temp.path());
        // A folder in the way makes the rename fail on every platform.
        fs::create_dir(&previous).unwrap();
        fs::write(previous.join("file"), "").unwrap();
        let mut log = Log::open(temp.path(), 10).unwrap();
        for i in 0..5 {
            log.write(format!("line {i}\n").as_bytes());
        }
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 5);
        fs::remove_dir_all(&previous).unwrap();
        log.failed = Some(Instant::now() - RETRY);
        log.write(b"line 5\n");
        let [previous, current] = read(temp.path());
        assert_eq!(previous.lines().count(), 5);
        assert_eq!(current, "line 5\n");
    }

    #[test]
    fn follow_continues_across_replacements() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut log = Log::open(dir, SMALL).unwrap();
        log.write(b"before\n");
        let live = AtomicBool::new(true);
        let mut out = Vec::new();
        thread::scope(|scope| {
            let reader = scope.spawn(|| {
                show(dir, 1, true, &mut out, || Ok(live.load(Ordering::SeqCst))).unwrap();
            });
            // Less than two files between two looks of the reader.
            for batch in 0..6 {
                thread::sleep(Duration::from_millis(250));
                for i in 0..300 {
                    log.write(format!("{batch}-{i:03}--------\n").as_bytes());
                }
            }
            live.store(false, Ordering::SeqCst);
            reader.join().unwrap();
        });
        let mut expected = "before\n".to_owned();
        for batch in 0..6 {
            for i in 0..300 {
                expected.push_str(&format!("{batch}-{i:03}--------\n"));
            }
        }
        assert_eq!(String::from_utf8(out).unwrap(), expected);
        assert!(paths(dir)[0].exists());
    }

    #[test]
    fn an_oversized_file_of_an_earlier_version_is_shortened() {
        let temp = tempfile::tempdir().unwrap();
        let line = |i: usize| format!("old {i:06}\n");
        let old: String = (0..20_000).map(line).collect();
        let [previous, path] = paths(temp.path());
        fs::write(&path, &old).unwrap();
        // A reader that still has the old file open must not get in the way.
        let _open = File::open(&path).unwrap();
        let mut log = Log::open(temp.path(), SMALL).unwrap();
        log.start();
        let kept = fs::read_to_string(&previous).unwrap();
        assert!(kept.len() as u64 <= SMALL && old.ends_with(&kept) && kept.starts_with("old "));
        let current = fs::read_to_string(&path).unwrap();
        assert!(
            current.starts_with("===== 20") && current.ends_with(" 시작 =====\n"),
            "{current}"
        );
        assert!(shown(temp.path(), 2).starts_with("old 019999\n====="));
    }
}
