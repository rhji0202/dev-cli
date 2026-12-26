use crate::{
    Error, Result,
    catalog::{self, Catalog, Local, Projects},
    cli::Backup,
    safe_fs::{self, error},
    storage,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const LIMIT: u64 = 8 * 1024 * 1024;
const SERVERS: &str = "servers.toml";
const GROUPS: &str = "workspaces.toml";
type Files = BTreeMap<String, String>;
type Groups = BTreeMap<String, Vec<String>>;

fn digest(bytes: &[u8]) -> Result<String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mut out = [0u8; 32];
        let size = u32::try_from(bytes.len()).map_err(|_| Error::run("설정 크기 초과"))?;
        #[cfg(windows)]
        {
            use windows_sys::Win32::Security::Cryptography::{
                BCRYPT_SHA256_ALG_HANDLE, BCryptHash,
            };
            // Input and output remain live and have exactly the supplied lengths.
            if unsafe {
                BCryptHash(
                    BCRYPT_SHA256_ALG_HANDLE,
                    std::ptr::null(),
                    0,
                    bytes.as_ptr(),
                    size,
                    out.as_mut_ptr(),
                    32,
                )
            } < 0
            {
                return Err(Error::run("SHA-256 계산 실패"));
            }
        }
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn CC_SHA256(data: *const u8, len: u32, out: *mut u8) -> *mut u8;
            }
            unsafe {
                CC_SHA256(bytes.as_ptr(), size, out.as_mut_ptr());
            }
        }
        Ok(out.iter().map(|b| format!("{b:02x}")).collect())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let mut child = Command::new("sha256sum")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(error)?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(bytes)
            .map_err(error)?;
        let output = child.wait_with_output().map_err(error)?;
        let hash = String::from_utf8_lossy(&output.stdout);
        hash.split_whitespace()
            .next()
            .filter(|id| output.status.success() && valid_id(id))
            .map(str::to_owned)
            .ok_or_else(|| Error::run("SHA-256 계산 실패"))
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn read(dir: &Path, name: &str) -> Result<Option<String>> {
    let path = dir.join(name);
    let Some(meta) = safe_fs::inspect(&path)? else {
        return Ok(None);
    };
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(Error::config(format!("{name}: 파일 종류 또는 크기 오류")));
    }
    fs::read_to_string(path).map(Some).map_err(error)
}
fn parse<T: DeserializeOwned>(text: &str) -> Result<T> {
    toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| Error::config("설정 형식 오류"))
}
fn encode<T: Serialize>(v: &T) -> Result<String> {
    toml::to_string(v).map_err(|_| Error::config("설정 저장 형식 오류"))
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u32,
    files: Files,
}

impl Archive {
    fn normalized(&self) -> Result<Files> {
        if self.version != 1
            || self.files.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "projects.toml" | "local.toml" | GROUPS | SERVERS
                )
            })
        {
            return Err(Error::config("지원하지 않는 스냅샷 형식 또는 경로"));
        }
        let get = |key: &str| {
            self.files
                .get(key)
                .ok_or_else(|| Error::config(format!("{key} 누락")))
        };
        let projects: Projects = parse(get("projects.toml")?)?;
        let local: Local = parse(get("local.toml")?)?;
        for path in std::iter::once(&local.root)
            .chain(local.paths.values())
            .chain(local.legacy_paths.values().flatten())
        {
            if path.components().any(|c| {
                c == std::path::Component::ParentDir
                    || safe_fs::protected_component(&c.as_os_str().to_string_lossy())
            }) {
                return Err(Error::config(
                    "설정 경로에 상위 이동 또는 보호된 구성 요소가 있습니다.",
                ));
            }
        }
        let mut result = Files::from([
            ("projects.toml".into(), encode(&projects)?),
            ("local.toml".into(), encode(&local)?),
        ]);
        let catalog =
            Catalog::build(projects, local).map_err(|_| Error::config("카탈로그 검증 실패"))?;
        if let Some(text) = self.files.get(SERVERS) {
            #[derive(Serialize, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Servers {
                servers: BTreeMap<String, Entry>,
            }
            #[derive(Serialize, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Entry {
                program: String,
                args: Vec<String>,
                cwd: Option<String>,
                port: Option<u16>,
                startup_timeout: Option<u16>,
            }
            let servers: Servers = parse(text)?;
            for (key, entry) in &servers.servers {
                if catalog.owner(key) != Some(key.as_str())
                    || !matches!(entry.program.as_str(), "npm" | "pnpm" | "yarn" | "bun")
                    || entry.args != ["run", "dev"]
                    || entry.cwd.as_deref().is_some_and(|p| p != ".")
                    || entry.port == Some(0)
                    || entry
                        .startup_timeout
                        .is_some_and(|s| !(1..=3600).contains(&s))
                {
                    return Err(Error::config(
                        "실행 설정의 임의 프로그램·인자·경로는 백업할 수 없습니다.",
                    ));
                }
            }
            result.insert(SERVERS.into(), encode(&servers)?);
        }
        if let Some(text) = self.files.get(GROUPS) {
            let groups: Groups = parse(text)?;
            let mut names = BTreeSet::new();
            for (name, members) in &groups {
                let mut unique = BTreeSet::new();
                if !catalog::valid_name(name)
                    || !names.insert(name.to_lowercase())
                    || members.is_empty()
                    || members.iter().any(|m| {
                        // Members that are not catalog names are named servers.
                        catalog.owner(m).is_some_and(|o| o != m) || !unique.insert(m.to_lowercase())
                    })
                {
                    return Err(Error::config("그룹 이름 또는 멤버 오류"));
                }
            }
            result.insert(GROUPS.into(), encode(&groups)?);
        }
        Ok(result)
    }
}
fn load(dir: &Path, id: &str) -> Result<Archive> {
    if !valid_id(id) {
        return Err(Error::config("64자리 소문자 SHA-256 ID가 필요합니다."));
    }
    let bytes = read(dir, &format!("{id}.json"))?.ok_or_else(|| Error::run("스냅샷 없음"))?;
    if digest(bytes.as_bytes())? != id {
        return Err(Error::run("스냅샷 체크섬 불일치"));
    }
    let archive: Archive =
        serde_json::from_str(&bytes).map_err(|_| Error::config("스냅샷 JSON 오류"))?;
    if archive.normalized()? != archive.files {
        return Err(Error::config("비표준 설정 내용"));
    }
    Ok(archive)
}
pub fn recover(id: Option<&str>, apply: bool) -> Result<()> {
    let dir = catalog::config_dir()?;
    safe_fs::config(&dir)?;
    // Check the snapshot before finishing an interrupted save.
    let archive = id.map(|id| load(&dir.join("backups"), id)).transpose()?;
    let interrupted = safe_fs::inspect(&dir.join(".dev-cli-transaction.json"))?.is_some();
    let _lock = apply.then(|| storage::writer(&dir)).transpose()?;
    let tag = if apply { "" } else { "[dry-run] " };
    if interrupted {
        println!("{tag}중단된 설정 저장 복구");
    }
    let Some(archive) = archive else {
        if !interrupted {
            println!("{tag}중단된 설정 저장이 없습니다.");
        }
        return Ok(());
    };
    let before = storage::Snapshot::read(&dir)?;
    let mut repaired = Vec::new();
    let mut repair = |key: &'static str, broken: bool, text: &String| {
        if broken {
            repaired.push(key);
            archive.files[key].clone()
        } else {
            text.clone()
        }
    };
    let after = storage::Snapshot {
        shared: repair(
            "projects.toml",
            parse::<Projects>(&before.shared).is_err(),
            &before.shared,
        ),
        local: repair(
            "local.toml",
            parse::<Local>(&before.local).is_err(),
            &before.local,
        ),
    };
    Catalog::parse(&dir, &after)?;
    if apply && (before.shared != after.shared || before.local != after.local) {
        // Keep damaged bytes outside the portable backup collection for manual salvage.
        for (old, new) in [
            (&before.shared, &after.shared),
            (&before.local, &after.local),
        ] {
            if old != new {
                let p = dir.join(format!(".damaged-{}", digest(old.as_bytes())?));
                if read(&dir, p.file_name().unwrap().to_str().unwrap())?.as_ref() != Some(old) {
                    safe_fs::create_file(&p, old)?;
                }
            }
        }
        storage::save(&dir, before, after)?;
    }
    for key in &repaired {
        println!("{tag}복원 {key}");
    }
    if repaired.is_empty() {
        println!("{tag}손상된 카탈로그 파일이 없습니다.");
    }
    Ok(())
}

pub fn run(cmd: Backup) -> Result<()> {
    let dir = catalog::config_dir()?;
    safe_fs::local_path(&dir)?;
    let backups = dir.join("backups");
    safe_fs::directory(&backups, false)?;
    if safe_fs::inspect(&dir.join(".dev-cli-transaction.json"))?.is_some() {
        return Err(Error::run("중단된 설정 저장을 먼저 복구하세요."));
    }
    match cmd {
        Backup::List => {
            if safe_fs::inspect(&backups)?.is_some() {
                let mut ids = Vec::new();
                for item in fs::read_dir(&backups).map_err(error)? {
                    let path = item.map_err(error)?.path();
                    if path.extension().is_some_and(|e| e == "json")
                        && let Some(id) = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .filter(|s| valid_id(s))
                    {
                        ids.push(id.to_owned());
                    }
                }
                ids.sort();
                for id in ids {
                    println!("{id}");
                }
            }
        }
        Backup::Verify { id } => {
            load(&backups, &id)?;
            println!("검증 완료 {id}");
        }
        Backup::Create {
            mode,
            include_servers,
        } => {
            safe_fs::config(&dir)?;
            let _lock = (!mode.dry_run).then(|| storage::writer(&dir)).transpose()?;
            let mut archive = Archive {
                version: 1,
                files: Files::new(),
            };
            for key in ["projects.toml", "local.toml", GROUPS]
                .into_iter()
                .chain(include_servers.then_some(SERVERS))
            {
                if let Some(text) = read(&dir, key)? {
                    archive.files.insert(key.into(), text);
                }
            }
            archive.files = archive.normalized()?;
            let data =
                serde_json::to_string_pretty(&archive).map_err(|_| Error::run("직렬화 실패"))?;
            if data.len() as u64 > LIMIT {
                return Err(Error::config("스냅샷 크기 초과"));
            }
            let id = digest(data.as_bytes())?;
            let path = backups.join(format!("{id}.json"));
            let status = if mode.dry_run {
                "[dry-run] 저장"
            } else if safe_fs::inspect(&path)?.is_some() {
                load(&backups, &id)?;
                "같은 스냅샷 유지"
            } else {
                safe_fs::create_file(&path, &data)?;
                "저장 완료"
            };
            println!(
                "{status} {} -> {}",
                archive.files.keys().cloned().collect::<Vec<_>>().join(", "),
                path.display()
            );
        }
        Backup::Restore { id, mode } => {
            let archive = load(&backups, &id)?;
            safe_fs::config(&dir)?;
            let _lock = (!mode.dry_run).then(|| storage::writer(&dir)).transpose()?;
            let mut missing = Vec::new();
            let mut conflicts = false;
            for (key, text) in &archive.files {
                match read(&dir, key)? {
                    None => missing.push((key.as_str(), text.as_str())),
                    Some(old) => {
                        let mut existing = Archive {
                            version: 1,
                            files: archive.files.clone(),
                        };
                        existing.files.insert(key.clone(), old);
                        if existing.normalized().is_ok_and(|v| v == archive.files) {
                            println!("기존 설정 유지 {key}");
                        } else {
                            println!("기존 설정 충돌 {key}");
                            conflicts = true;
                        }
                    }
                }
            }
            if conflicts {
                return Err(Error::run(
                    "기존 설정을 보존했습니다. 충돌 파일을 별도로 보관한 뒤 다시 실행하세요.",
                ));
            }
            if !mode.dry_run {
                install_missing(&dir, &missing)?;
            }
            let tag = if mode.dry_run { "[dry-run] " } else { "" };
            for (key, _) in missing {
                println!("{tag}복원 {}", dir.join(key).display());
            }
        }
    }
    Ok(())
}

fn install_missing(dir: &Path, missing: &[(&str, &str)]) -> Result<()> {
    let mut created: Vec<(&str, &str)> = Vec::new();
    for &(key, text) in missing {
        if let Err(e) = safe_fs::create_file(&dir.join(key), text) {
            for (k, v) in created.into_iter().rev() {
                if read(dir, k)?.as_deref() != Some(v) {
                    return Err(Error::run(
                        "복구 중 외부 변경 발견. 복원 결과를 확인하세요.",
                    ));
                }
                fs::remove_file(dir.join(k)).map_err(error)?;
            }
            return Err(e);
        }
        created.push((key, text));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unlisted_path_even_in_structurally_valid_archive() {
        let archive = Archive {
            version: 1,
            files: Files::from([("../env.toml".into(), "secret".into())]),
        };
        assert!(archive.normalized().is_err());
    }

    #[test]
    fn restore_rolls_back_when_later_destination_is_taken() {
        let temp = tempfile::tempdir().unwrap();
        let dir = fs::canonicalize(temp.path()).unwrap();
        fs::write(dir.join("projects.toml"), "external").unwrap();
        assert!(
            install_missing(
                &dir,
                &[("local.toml", "first"), ("projects.toml", "second")]
            )
            .is_err()
        );
        assert!(!dir.join("local.toml").exists());
        assert_eq!(fs::read(dir.join("projects.toml")).unwrap(), b"external");
    }
}
