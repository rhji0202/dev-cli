use crate::{Error, Result, init::link, safe_fs};
use std::{ffi::OsString, fs, path::Path};

pub(super) type Id = (u64, u128);
pub(super) enum Kind {
    File,
    Dir,
    Link,
    Other,
    Unreadable(String),
}
pub(super) struct Entry {
    pub name: OsString,
    pub kind: Kind,
    pub bytes: u64,
    pub id: Id,
}
fn kind(m: &fs::Metadata) -> Kind {
    if link(m) {
        Kind::Link
    } else if m.is_dir() {
        Kind::Dir
    } else if m.is_file() {
        Kind::File
    } else {
        Kind::Other
    }
}

#[cfg(unix)]
pub(super) fn file_info(_: &Path, m: &fs::Metadata) -> Result<(Id, u64)> {
    use std::os::unix::fs::MetadataExt;
    Ok(((m.dev(), m.ino() as u128), m.nlink()))
}
fn standard(path: &Path) -> Result<Vec<Entry>> {
    fs::read_dir(path)
        .map_err(safe_fs::error)?
        .map(|ent| {
            let ent = ent.map_err(safe_fs::error)?;
            // DirEntry::metadata does not follow symbolic links.
            let invalid = |reason: String| Entry {
                name: ent.file_name(),
                kind: Kind::Unreadable(reason),
                bytes: 0,
                id: (0, 0),
            };
            #[cfg(windows)]
            let metadata = fs::symlink_metadata(ent.path());
            #[cfg(unix)]
            let metadata = ent.metadata();
            let m = match metadata {
                Ok(m) => m,
                Err(e) => return Ok(invalid(e.to_string())),
            };
            let kind = kind(&m);
            let id = if matches!(kind, Kind::Dir | Kind::File) {
                match file_info(&ent.path(), &m) {
                    Ok((id, _)) => id,
                    Err(e) => return Ok(invalid(e.message)),
                }
            } else {
                (0, 0)
            };
            Ok(Entry {
                name: ent.file_name(),
                kind,
                id,
                bytes: m.len(),
            })
        })
        .collect()
}
#[cfg(unix)]
pub(super) fn directory(path: &Path, expected: Id) -> Result<Vec<Entry>> {
    let m = safe_fs::inspect(path)?.ok_or_else(|| Error::run("경로 없음"))?;
    if !m.is_dir() || file_info(path, &m)?.0 != expected {
        return Err(Error::run("디렉터리가 변경됨"));
    }
    standard(path)
}

#[cfg(windows)]
pub(super) use windows::{directory, file_info};
#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        fs::File,
        io,
        mem::{offset_of, size_of, size_of_val},
        os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
            ERROR_NOT_SUPPORTED,
        },
        Storage::FileSystem::*,
    };

    fn open(path: &Path, access: u32) -> Result<File> {
        File::options()
            .access_mode(access)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(safe_fs::error)
    }
    fn unsupported(e: &io::Error) -> bool {
        matches!(
            e.raw_os_error().map(|i| i as u32),
            Some(ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED)
        )
    }
    fn extended_id(f: &File) -> io::Result<Id> {
        let mut info = FILE_ID_INFO::default();
        // The output struct and the directory/file handle stay live through this call.
        if unsafe {
            GetFileInformationByHandleEx(
                f.as_raw_handle(),
                FileIdInfo,
                (&mut info as *mut FILE_ID_INFO).cast(),
                size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((
            info.VolumeSerialNumber,
            u128::from_le_bytes(info.FileId.Identifier),
        ))
    }
    fn info(f: &File) -> Result<(Id, u64)> {
        let mut basic = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut basic) } == 0 {
            return Err(safe_fs::error(io::Error::last_os_error()));
        }
        let id = match extended_id(f) {
            Ok(id) => id,
            Err(e) if unsupported(&e) => (
                basic.dwVolumeSerialNumber as u64,
                ((basic.nFileIndexHigh as u128) << 32) | basic.nFileIndexLow as u128,
            ),
            Err(e) => return Err(safe_fs::error(e)),
        };
        if id.1 == 0 {
            return Err(Error::run("파일 식별자를 확인할 수 없음"));
        }
        Ok((id, basic.nNumberOfLinks as u64))
    }
    pub(in crate::maintenance) fn file_info(path: &Path, _: &fs::Metadata) -> Result<(Id, u64)> {
        info(&open(path, FILE_READ_ATTRIBUTES)?)
    }
    pub(in crate::maintenance) fn directory(path: &Path, expected: Id) -> Result<Vec<Entry>> {
        let f = open(path, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)?;
        if !matches!(kind(&f.metadata().map_err(safe_fs::error)?), Kind::Dir) {
            return Err(Error::run("디렉터리 또는 연결 경로 변경"));
        }
        // Compare the opened directory with its parent's listing. Enumerate this same
        // handle even if the pathname changes while the batch is being consumed.
        match extended_id(&f) {
            Ok(id) if id != expected => return Err(Error::run("디렉터리 식별자 변경")),
            Ok(_) => match entries(&f, expected.0) {
                Ok(v) => return Ok(v),
                Err(e) if unsupported(&e) => {}
                Err(e) => return Err(safe_fs::error(e)),
            },
            Err(e) if unsupported(&e) => {}
            Err(e) => return Err(safe_fs::error(e)),
        }
        safe_fs::inspect(path)?;
        if info(&f)?.0 != expected {
            return Err(Error::run("디렉터리 식별자 변경"));
        }
        standard(path)
    }

    use windows_sys::{
        Wdk::{
            Foundation::OBJECT_ATTRIBUTES,
            Storage::FileSystem::{FILE_NETWORK_OPEN_INFORMATION, NtQueryFullAttributesFile},
        },
        Win32::Foundation::{
            OBJ_DONT_REPARSE, STATUS_INVALID_PARAMETER, STATUS_NOT_IMPLEMENTED,
            STATUS_NOT_SUPPORTED, UNICODE_STRING,
        },
    };
    fn logical_size(dir: &File, name: &[u16]) -> io::Result<(Kind, u64)> {
        // NTFS directory records can retain a stale length after a write through
        // another hard link. Query the entry relative to this already verified directory.
        let len = u16::try_from(size_of_val(name))
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        let string = UNICODE_STRING {
            Length: len,
            MaximumLength: len,
            Buffer: name.as_ptr().cast_mut(),
        };
        let attr = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: dir.as_raw_handle(),
            ObjectName: &string,
            Attributes: OBJ_DONT_REPARSE,
            ..Default::default()
        };
        let mut stat = FILE_NETWORK_OPEN_INFORMATION::default();
        let status = unsafe { NtQueryFullAttributesFile(&attr, &mut stat) };
        if matches!(
            status,
            STATUS_INVALID_PARAMETER | STATUS_NOT_IMPLEMENTED | STATUS_NOT_SUPPORTED
        ) {
            return Err(io::Error::from_raw_os_error(ERROR_NOT_SUPPORTED as i32));
        }
        if status < 0 {
            return Ok((
                Kind::Unreadable(format!("파일 정보 조회 실패 ({status:#x})")),
                0,
            ));
        }
        if stat.FileAttributes
            & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE)
            != 0
        {
            return Ok((Kind::Unreadable("파일 종류 변경".into()), 0));
        }
        Ok((
            Kind::File,
            u64::try_from(stat.EndOfFile)
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?,
        ))
    }

    fn entries(f: &File, volume: u64) -> io::Result<Vec<Entry>> {
        // One aligned buffer supplies names, logical sizes, reparse flags and 128-bit
        // file IDs for a whole batch. Only plausible cleanup candidates need handles.
        let mut buf = [0u64; 2048];
        let mut result = Vec::new();
        loop {
            if unsafe {
                GetFileInformationByHandleEx(
                    f.as_raw_handle(),
                    FileIdExtdDirectoryInfo,
                    buf.as_mut_ptr().cast(),
                    size_of_val(&buf) as u32,
                )
            } == 0
            {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                    return Ok(result);
                }
                return Err(e);
            }
            let mut off = 0;
            loop {
                let invalid = || io::Error::new(io::ErrorKind::InvalidData, "잘못된 디렉터리 항목");
                if off % 8 != 0 || off + size_of::<FILE_ID_EXTD_DIR_INFO>() > size_of_val(&buf) {
                    return Err(invalid());
                }
                // Alignment and bounds for the fixed header were checked above.
                let record = unsafe {
                    &*buf
                        .as_ptr()
                        .cast::<u8>()
                        .add(off)
                        .cast::<FILE_ID_EXTD_DIR_INFO>()
                };
                let len = record.FileNameLength as usize;
                let next = record.NextEntryOffset as usize;
                let start = off + offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
                if !len.is_multiple_of(2)
                    || len == 0
                    || len > size_of_val(&buf) - start
                    || next != 0 && (next > size_of_val(&buf) - off || off + next < start + len)
                {
                    return Err(invalid());
                }
                let name = unsafe {
                    std::slice::from_raw_parts(
                        buf.as_ptr().cast::<u8>().add(start).cast::<u16>(),
                        len / 2,
                    )
                };
                if name != [46] && name != [46, 46] {
                    let attr = record.FileAttributes;
                    let kind = if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        Kind::Link
                    } else if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                        Kind::Dir
                    } else if attr & FILE_ATTRIBUTE_DEVICE != 0 {
                        Kind::Other
                    } else {
                        Kind::File
                    };
                    let id = u128::from_le_bytes(record.FileId.Identifier);
                    if id == 0 && matches!(kind, Kind::File | Kind::Dir) {
                        // Some providers cannot supply IDs in directory listings.
                        return Err(io::Error::from_raw_os_error(ERROR_NOT_SUPPORTED as i32));
                    }
                    let (kind, bytes) = if matches!(kind, Kind::File) {
                        logical_size(f, name)?
                    } else {
                        (kind, 0)
                    };
                    result.push(Entry {
                        name: OsString::from_wide(name),
                        kind,
                        bytes,
                        id: (volume, id),
                    });
                }
                if next == 0 {
                    break;
                }
                off += next;
            }
        }
    }
}
