use crate::{
    Error, Result,
    catalog::{self, Catalog, Kind, Local, Project, Projects},
    cli::RestoreOptions,
    doctor, edit, remote, safe_fs,
    storage::{self, Snapshot},
};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use toml_edit::{Item, value};

const EMPTY: &str = "version = 1\n";
const LIMIT: u64 = 4 * 1024 * 1024;

fn read_file(path: &Path) -> Result<Option<String>> {
    let Some(m) = safe_fs::inspect(path)? else {
        return Ok(None);
    };
    if !m.is_file() || m.len() > LIMIT {
        return Err(Error::config("4 MiB 이하 일반 TOML 파일이 필요합니다."));
    }
    let mut s = String::new();
    fs::File::open(path)
        .map_err(safe_fs::error)?
        .take(LIMIT + 1)
        .read_to_string(&mut s)
        .map_err(safe_fs::error)?;
    if s.len() as u64 > LIMIT {
        return Err(Error::config("설정 파일이 너무 큽니다."));
    }
    Ok(Some(s))
}

fn exchange(path: &Path, dir: &Path) -> Result<PathBuf> {
    let mut p = safe_fs::absolute(path)?;
    if safe_fs::inspect(&p)?.is_some_and(|m| m.is_dir()) {
        p.push("projects.toml");
    }
    if safe_fs::under(&p, dir)
        || p.file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("local.toml"))
    {
        return Err(Error::config(
            "공유 파일은 활성 설정 폴더 밖에 지정하세요. local.toml은 장치 전용입니다.",
        ));
    }
    Ok(p)
}

fn projects(text: &str) -> Result<Projects> {
    toml::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::config("공통 목록의 TOML 형식 또는 필드가 잘못되었습니다."))
}
fn portable(projects: &Projects) -> Result<()> {
    if projects.version != 1 {
        return Err(Error::config("공통 목록 version = 1이 필요합니다."));
    }
    let mut names = std::collections::BTreeSet::new();
    for (name, p) in &projects.projects {
        for n in std::iter::once(name).chain(&p.aliases) {
            if !catalog::valid_name(n) || !names.insert(n.to_lowercase()) {
                return Err(Error::config("공통 목록의 이름 또는 별칭 충돌입니다."));
            }
        }
        let relative = catalog::portable_path(&p.path)
            .map_err(|_| Error::config("공통 목록에 잘못된 상대 경로가 있습니다."))?;
        if p.path.starts_with("~/")
            || p.path.starts_with("~\\")
            || relative
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(s) => s.to_str(),
                    _ => None,
                })
                .any(|s| !safe_fs::segment_safe(s) || safe_fs::protected_component(s))
            || p.tools.iter().any(|t| !catalog::valid_tool(t))
            || p.remote
                .as_ref()
                .is_some_and(|u| p.kind != Kind::Repo || remote::https(u).is_none())
        {
            return Err(Error::config(
                "프로젝트 경로, tools 또는 remote를 확인하세요.",
            ));
        }
    }
    Ok(())
}

pub fn export(path: &Path, apply: bool) -> Result<()> {
    let dir = catalog::config_dir()?;
    safe_fs::config(&dir)?;
    let dest = exchange(path, &dir)?;
    let previous = read_file(&dest)?;
    let files = storage::snapshot(&dir)?;
    let mut shared = projects(&files.shared)?;
    portable(&shared)?;
    let catalog = Catalog::parse(&dir, &files)?;
    let mut program = None;
    for (name, p) in &mut shared.projects {
        if p.kind == Kind::Repo && p.remote.is_none() {
            let git = match &program {
                Some(g) => g,
                None => program.insert(remote::git()?),
            };
            p.remote = remote::discover(catalog.path(name), git)?;
        }
        if let Some(url) = &p.remote {
            println!("[origin] {name}  {url}");
        } else if p.kind == Kind::Repo {
            println!("[skipped] {name}  안전한 origin 없음");
        }
    }
    let body =
        toml::to_string_pretty(&shared).map_err(|_| Error::config("공통 목록 직렬화 실패"))?;
    if body.len() as u64 > LIMIT {
        return Err(Error::config("내보낼 공통 목록이 너무 큽니다."));
    }
    if previous.as_deref() == Some(&body) {
        println!("[skipped] 같은 파일이 이미 있습니다.");
        return Ok(());
    }
    if previous.is_some() {
        return Err(Error::run("내보내기 충돌. 다른 파일 이름을 지정하세요."));
    }
    safe_fs::outside_repo(
        dest.parent()
            .ok_or_else(|| Error::run("공유 폴더가 필요합니다."))?,
    )?;
    if apply {
        safe_fs::create_file(&dest, &body)?;
    }
    println!(
        "[{}] 공통 목록 {}개 (복제 정보 {}개) → {}",
        if apply { "applied" } else { "planned" },
        shared.projects.len(),
        shared
            .projects
            .values()
            .filter(|p| p.remote.is_some())
            .count(),
        dest.display()
    );
    Ok(())
}

fn load_bundle(path: &Path, dir: &Path) -> Result<Projects> {
    let p = exchange(path, dir)?;
    let text = read_file(&p)?.ok_or_else(|| Error::config("가져올 공통 파일이 없습니다."))?;
    let shared = projects(&text)?;
    portable(&shared)?;
    Ok(shared)
}

fn merge(shared: &str, bundle: Projects) -> Result<String> {
    let mut existing = projects(shared)?;
    let mut doc = edit::parse(shared)?;
    let mut changed = false;
    for (name, p) in bundle.projects {
        if let Some(old) = existing.projects.get_mut(&name) {
            if *old == p {
                continue;
            }
            let mut enriched = old.clone();
            if enriched.remote.is_none() {
                enriched.remote.clone_from(&p.remote);
            }
            // Missing remote in an older bundle never removes a known URL.
            let incoming = Project {
                remote: p.remote.clone().or_else(|| old.remote.clone()),
                ..p
            };
            if enriched != incoming {
                return Err(Error::config(format!("프로젝트 정의 충돌: {name}")));
            }
            if enriched.remote != old.remote {
                println!(
                    "복제 정보 추가: {name}  {}",
                    enriched.remote.as_deref().unwrap()
                );
                doc["projects"][&name]["remote"] = value(enriched.remote.as_deref().unwrap());
                changed = true;
            }
        } else {
            let path = catalog::portable_path(&p.path)?;
            if existing.projects.values().any(|e| {
                catalog::portable_path(&e.path)
                    .is_ok_and(|v| safe_fs::key(&v) == safe_fs::key(&path))
            }) {
                return Err(Error::config(format!("공통 경로 충돌: {name}")));
            }
            let snippet = toml::to_string(&p).map_err(|_| Error::config("프로젝트 직렬화 오류"))?;
            println!(
                "목록 추가: {name}  {}  {}",
                p.path,
                p.remote.as_deref().unwrap_or("복제 정보 없음")
            );
            let item = Item::Table(edit::parse(&snippet)?.into_table());
            edit::table(&mut doc, "projects")?.insert(&name, item);
            existing.projects.insert(name, p);
            changed = true;
        }
    }
    Ok(if changed {
        edit::render(&doc, shared)
    } else {
        shared.to_owned()
    })
}

struct Settings {
    shared: Option<String>,
    local: Option<String>,
}
impl Settings {
    fn load(dir: &Path) -> Result<Self> {
        safe_fs::config(dir)?;
        if dir
            .join("projects.toml")
            .try_exists()
            .map_err(safe_fs::error)?
            && dir
                .join("local.toml")
                .try_exists()
                .map_err(safe_fs::error)?
        {
            let snapshot = storage::snapshot(dir)?;
            Ok(Self {
                shared: Some(snapshot.shared),
                local: Some(snapshot.local),
            })
        } else {
            Self::read(dir)
        }
    }
    fn read(dir: &Path) -> Result<Self> {
        safe_fs::config(dir)?;
        if dir
            .join(".dev-cli-transaction.json")
            .try_exists()
            .map_err(safe_fs::error)?
        {
            return Err(Error::run("중단된 add/remove를 완료한 뒤 다시 실행하세요."));
        }
        Ok(Self {
            shared: read_file(&dir.join("projects.toml"))?,
            local: read_file(&dir.join("local.toml"))?,
        })
    }

    fn save(self, dir: &Path, after: Snapshot, apply: bool) -> Result<()> {
        let local_new = self.local.is_none();
        let shared_changed = self.shared.as_ref() != Some(&after.shared);
        if !local_new && !shared_changed {
            println!("[skipped] 장치 설정과 공통 목록 보존");
            return Ok(());
        }
        let status = if apply { "applied" } else { "planned" };
        safe_fs::outside_repo(dir)?;
        if apply {
            safe_fs::directory(dir, true)?;
            let _lock = storage::writer(dir)?;
            let now = Settings::read(dir)?;
            if self.shared != now.shared || self.local != now.local {
                return Err(Error::run("설정이 동시에 변경되었습니다. 다시 실행하세요."));
            }
            if local_new {
                safe_fs::create_file(&dir.join("local.toml"), &after.local)?;
            }
            if shared_changed {
                match self.shared {
                    None => safe_fs::create_file(&dir.join("projects.toml"), &after.shared)?,
                    Some(shared) => storage::save(
                        dir,
                        Snapshot {
                            shared,
                            local: after.local.clone(),
                        },
                        after,
                    )?,
                }
            }
        }
        if local_new {
            println!("[{status}] local.toml 초기화");
        }
        if shared_changed {
            println!("[{status}] projects.toml 저장");
        }
        Ok(())
    }
}

pub fn import(path: &Path, apply: bool) -> Result<()> {
    let dir = catalog::config_dir()?;
    let before = Settings::load(&dir)?;
    let (Some(shared), Some(local)) = (&before.shared, &before.local) else {
        return Err(Error::config(
            "초기 설정이 필요합니다. dev bootstrap --from을 사용하세요.",
        ));
    };
    let after = Snapshot {
        shared: merge(shared, load_bundle(path, &dir)?)?,
        local: local.clone(),
    };
    let catalog = Catalog::parse(&dir, &after)?;
    println!("병합 후 대상 {}개", catalog.projects.len());
    before.save(&dir, after, apply)
}

pub fn bootstrap(
    from: Option<&Path>,
    root: Option<PathBuf>,
    editor: Option<String>,
    options: &RestoreOptions,
) -> Result<u8> {
    let dir = catalog::config_dir()?;
    let before = Settings::load(&dir)?;
    let local = match &before.local {
        Some(text) => {
            if root.is_some() || editor.is_some() {
                println!("[skipped] 기존 local.toml의 root와 editor를 사용합니다.");
            }
            text.clone()
        }
        None => {
            let root = match root {
                Some(p) if p.starts_with("~") => catalog::device_path(&p, None)?,
                Some(p) => safe_fs::absolute(&p)?,
                None => catalog::home()?.join("dev"),
            };
            let l = Local {
                root,
                editor: editor.unwrap_or_else(|| "code".into()),
                paths: BTreeMap::new(),
                legacy_paths: BTreeMap::new(),
            };
            toml::to_string_pretty(&l).map_err(|_| Error::config("장치 설정 초기화 실패"))?
        }
    };
    let base = before.shared.as_deref().unwrap_or(EMPTY);
    let shared = match from {
        Some(path) => merge(base, load_bundle(path, &dir)?)?,
        None => base.to_owned(),
    };
    let after = Snapshot { shared, local };
    let catalog = Catalog::parse(&dir, &after)?;
    before.save(&dir, after, options.mode.apply)?;
    doctor::restore_report(
        &catalog,
        None,
        options.mirror_dir.as_deref(),
        options.mode.apply,
        false,
    )
}
