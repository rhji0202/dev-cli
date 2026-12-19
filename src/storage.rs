use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const LOCK: &str = ".dev-cli.lock";
const JOURNAL: &str = ".dev-cli-transaction.json";
const SHARED: &str = "projects.toml";
const LOCAL: &str = "local.toml";

fn failure(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::run(format!("{}: {e}", path.display()))
}

#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub shared: String,
    pub local: String,
}

impl Snapshot {
    pub fn read(dir: &Path) -> Result<Self> {
        let read = |name| {
            let path = dir.join(name);
            fs::read_to_string(&path).map_err(|e| {
                Error::config(format!(
                    "{}: {e}. dev init 또는 설정 경로를 확인하세요.",
                    path.display()
                ))
            })
        };
        Ok(Self {
            shared: read(SHARED)?,
            local: read(LOCAL)?,
        })
    }
}

pub fn snapshot(dir: &Path) -> Result<Snapshot> {
    crate::safe_fs::config(dir)?;
    let path = dir.join(LOCK);
    match File::open(&path) {
        Ok(lock) => {
            lock.lock_shared().map_err(|e| failure(&path, e))?;
            if dir
                .join(JOURNAL)
                .try_exists()
                .map_err(|e| failure(dir, e))?
            {
                return Err(Error::run(
                    "중단된 설정 저장이 있습니다. 직전 add/remove 명령을 다시 실행하세요.",
                ));
            }
            Snapshot::read(dir)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let result = Snapshot::read(dir);
            // The first writer creates a permanent lock file before reading either TOML.
            if path.try_exists().map_err(|e| failure(&path, e))? {
                snapshot(dir)
            } else {
                result
            }
        }
        Err(e) => Err(failure(&path, e)),
    }
}

fn stage(dir: &Path, name: &str, data: &str) -> Result<NamedTempFile> {
    let path = dir.join(name);
    let err = |e| failure(&path, e);
    let mut temp = NamedTempFile::new_in(dir).map_err(err)?;
    if name != JOURNAL {
        let metadata = fs::symlink_metadata(&path).map_err(err)?;
        if !metadata.is_file() || metadata.permissions().readonly() {
            return Err(failure(&path, "쓰기 가능한 일반 설정 파일이 필요합니다."));
        }
        temp.as_file()
            .set_permissions(metadata.permissions())
            .map_err(err)?;
    }
    #[cfg(windows)]
    if name == JOURNAL {
        crate::safe_fs::owner_only(temp.path())?;
    }
    temp.write_all(data.as_bytes()).map_err(err)?;
    temp.as_file().sync_all().map_err(err)?;
    Ok(temp)
}

fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| failure(dir, e))?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

fn install(dir: &Path, name: &str, temp: NamedTempFile) -> Result<()> {
    let path = dir.join(name);
    temp.persist(&path).map_err(|e| failure(&path, e.error))?;
    sync_dir(dir)
}

// Keep the catalog identity stable throughout a device-local read/modify/write.
pub fn device_catalog(dir: &Path, write: bool) -> Result<(crate::catalog::Catalog, Option<File>)> {
    let lock = write.then(|| writer(dir)).transpose()?;
    let files = if write {
        Snapshot::read(dir)?
    } else {
        snapshot(dir)?
    };
    Ok((crate::catalog::Catalog::parse(dir, &files)?, lock))
}

pub fn device_text(dir: &Path, name: &str) -> Result<Option<String>> {
    let path = dir.join(name);
    let Some(meta) = crate::safe_fs::inspect(&path)? else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Err(Error::config(format!("{name}: 일반 파일이 필요합니다.")));
    }
    fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| failure(&path, e))
}

pub fn save_device(dir: &Path, name: &str, text: &str) -> Result<()> {
    let path = dir.join(name);
    if crate::safe_fs::metadata(&path)?.is_some_and(|m| !m.is_file() || m.permissions().readonly())
    {
        return Err(Error::config(format!(
            "{name}: 쓰기 가능한 일반 파일이 필요합니다."
        )));
    }
    // NamedTempFile creates a private file (0600 on Unix) before any value is written.
    let mut tmp = NamedTempFile::new_in(dir).map_err(|e| failure(&path, e))?;
    #[cfg(windows)]
    crate::safe_fs::owner_only(tmp.path())?;
    tmp.write_all(text.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|e| failure(&path, e))?;
    install(dir, name, tmp)
}

#[derive(Serialize, Deserialize)]
struct Transaction {
    before: Snapshot,
    after: Snapshot,
}

fn clear_journal(dir: &Path) -> Result<()> {
    let path = dir.join(JOURNAL);
    fs::remove_file(&path).map_err(|e| failure(&path, e))?;
    sync_dir(dir)
}

// local.toml is replaced first. The projects.toml rename commits both changes.
fn recover(dir: &Path) -> Result<()> {
    let path = dir.join(JOURNAL);
    let data = match fs::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(failure(&path, e)),
    };
    let txn: Transaction = serde_json::from_slice(&data).map_err(|_| {
        failure(
            &path,
            "손상된 복구 기록입니다. 원본을 보관하고 검증된 백업을 확인하세요.",
        )
    })?;
    let now = Snapshot::read(dir)?;
    if now.shared == txn.before.shared && now.local == txn.after.local {
        install(dir, LOCAL, stage(dir, LOCAL, &txn.before.local)?)?;
    } else if !(now.shared == txn.before.shared && now.local == txn.before.local
        || now.shared == txn.after.shared && now.local == txn.after.local)
    {
        return Err(failure(
            &path,
            "외부에서 설정을 변경하여 자동 복구할 수 없습니다. 두 TOML과 복구 기록을 확인하세요.",
        ));
    }
    clear_journal(dir)
}

pub fn writer(dir: &Path) -> Result<File> {
    crate::safe_fs::config(dir)?;
    let path = dir.join(LOCK);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| failure(&path, e))?;
    file.lock().map_err(|e| failure(&path, e))?;
    recover(dir)?;
    Ok(file)
}

pub fn save(dir: &Path, before: Snapshot, after: Snapshot) -> Result<()> {
    let shared = stage(dir, SHARED, &after.shared)?;
    let local = (before.local != after.local)
        .then(|| stage(dir, LOCAL, &after.local))
        .transpose()?;
    let current = Snapshot::read(dir)?;
    if current.shared != before.shared || current.local != before.local {
        return Err(Error::run(
            "편집 중에 설정이 변경되었습니다. 다시 실행하세요.",
        ));
    }
    let Some(local) = local else {
        return install(dir, SHARED, shared);
    };
    let data = serde_json::to_string(&Transaction { before, after })
        .map_err(|e| Error::run(e.to_string()))?;
    install(dir, JOURNAL, stage(dir, JOURNAL, &data)?)?;
    if let Err(error) = install(dir, LOCAL, local).and_then(|()| install(dir, SHARED, shared)) {
        recover(dir)?;
        return Err(error);
    }
    clear_journal(dir)
}
