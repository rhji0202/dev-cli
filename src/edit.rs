use crate::{
    Error, Result,
    catalog::{self, Catalog, Kind},
    remote, scan,
    server::{self, Removal},
    storage::{self, Snapshot},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, value};

pub(crate) fn parse(text: &str) -> Result<DocumentMut> {
    text.trim_start_matches('\u{feff}')
        .parse()
        .map_err(|e: toml_edit::TomlError| Error::config(e.to_string()))
}

pub(crate) fn render(doc: &DocumentMut, original: &str) -> String {
    let mut s = doc.to_string();
    if original.starts_with('\u{feff}') {
        s.insert(0, '\u{feff}');
    }
    if original.contains("\r\n") && !original.replace("\r\n", "").contains('\n') {
        s = s.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    s
}

pub(crate) fn table<'a>(doc: &'a mut DocumentMut, key: &str) -> Result<&'a mut dyn TableLike> {
    doc.entry(key)
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| Error::config(format!("설정 테이블이 필요합니다: {key}")))
}

struct Edit {
    message: String,
    local_changed: bool,
    removal: Option<Removal>,
}

fn change(
    dry: bool,
    edit: impl FnOnce(&Catalog, &mut DocumentMut, &mut DocumentMut) -> Result<Edit>,
) -> Result<()> {
    let message = update(dry, edit)?;
    println!("{}{message}", if dry { "[dry-run] " } else { "" });
    Ok(())
}

fn update(
    dry: bool,
    edit: impl FnOnce(&Catalog, &mut DocumentMut, &mut DocumentMut) -> Result<Edit>,
) -> Result<String> {
    let dir = catalog::config_dir()?;
    let _lock = (!dry).then(|| storage::writer(&dir)).transpose()?;
    let original = if dry {
        storage::snapshot(&dir)?
    } else {
        Snapshot::read(&dir)?
    };
    let catalog = Catalog::parse(&dir, &original)?;
    let mut shared = parse(&original.shared)?;
    let mut local = parse(&original.local)?;
    let Edit {
        message,
        local_changed,
        removal,
    } = edit(&catalog, &mut shared, &mut local)?;
    let after = Snapshot {
        shared: render(&shared, &original.shared),
        local: if local_changed {
            render(&local, &original.local)
        } else {
            original.local.clone()
        },
    };
    Catalog::parse(&dir, &after)?;
    if !dry {
        let save = || storage::save(&dir, original, after);
        match removal {
            Some(removal) => removal.apply(&dir, save)?,
            None => save()?,
        }
    }
    Ok(message)
}

/// Adds clone addresses to registered projects that have none.
pub fn add_remotes(remotes: &[(&str, String)]) -> Result<()> {
    update(false, |catalog, shared, _| {
        let projects = table(shared, "projects")?;
        for (name, url) in remotes {
            if catalog
                .projects
                .get(*name)
                .is_some_and(|p| p.remote.is_none())
                && let Some(project) = projects.get_mut(name).and_then(Item::as_table_like_mut)
            {
                project.insert("remote", value(url));
            }
        }
        Ok(Edit {
            message: String::new(),
            local_changed: false,
            removal: None,
        })
    })?;
    Ok(())
}

pub(crate) fn remote_message(remote: &std::result::Result<String, String>) -> String {
    match remote {
        Ok(url) => format!("복제 정보: {url}"),
        Err(reason) => format!("복제 정보 없음: {reason} 새 PC에서 자동으로 복원할 수 없습니다."),
    }
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::config(format!("UTF-8 경로가 필요합니다: {}", path.display())))
}

fn portable(path: &Path) -> Result<String> {
    let raw = utf8(path)?.replace(std::path::MAIN_SEPARATOR, "/");
    let raw = if raw.is_empty() { ".".to_owned() } else { raw };
    if catalog::portable_path(&raw)? != path && !path.as_os_str().is_empty() {
        return Err(Error::config(format!(
            "이식 가능한 경로가 필요합니다: {raw}"
        )));
    }
    Ok(raw)
}

pub fn add(path: &Path, name: Option<String>, aliases: Vec<String>, dry: bool) -> Result<()> {
    let input = if path.starts_with("~") {
        catalog::device_path(path, None)?
    } else {
        std::path::absolute(path).map_err(|e| Error::run(e.to_string()))?
    };
    let dir = catalog::config_dir()?;
    change(dry, |catalog, shared, local| {
        let (actual, kind) = scan::validate(&input, &mut None)?;
        if let Some(owner) = scan::Registered::new(catalog)?.owner(&input, &actual) {
            return Err(Error::config(format!(
                "이미 등록된 경로: {owner} ({})",
                input.display()
            )));
        }
        let root = fs::canonicalize(&catalog.root)
            .map_err(|e| Error::run(format!("{}: {e}", catalog.root.display())))?;
        let name = match name {
            Some(n) => n,
            None => scan::basename(&input, kind)?.to_owned(),
        };
        let mut names = std::collections::BTreeSet::new();
        for id in std::iter::once(&name).chain(&aliases) {
            if !catalog::valid_name(id) {
                return Err(Error::config(format!("잘못된 이름 또는 별칭: {id:?}")));
            }
            if catalog.owner(id).is_some() || !names.insert(id.to_lowercase()) {
                return Err(Error::config(format!("이름 또는 별칭 충돌: {id}")));
            }
            if let Some(project) = server::server_project(&dir, id)? {
                return Err(Error::config(format!(
                    "이름 또는 별칭이 {project}의 추가 서버와 겹칩니다: {id}. --name이나 --alias로 다른 이름을 지정하세요."
                )));
            }
        }
        let relative = actual
            .strip_prefix(&root)
            .ok()
            .filter(|p| kind != Kind::Workspace || catalog::workspace_path(p))
            .map(Path::to_owned);
        let external = relative.is_none();
        let path = match relative {
            Some(path) => portable(&path)?,
            None => portable(&PathBuf::from(
                input
                    .file_name()
                    .ok_or_else(|| Error::config("공통 경로 이름이 필요합니다."))?,
            ))?,
        };
        if catalog
            .projects
            .values()
            .any(|p| catalog::portable_path(&p.path).ok() == catalog::portable_path(&path).ok())
        {
            return Err(Error::config(format!("공통 설정 경로 중복: {path}")));
        }
        let mut project = Table::new();
        project.insert("kind", value(kind.to_string()));
        project.insert("path", value(&path));
        let remote = (kind == Kind::Repo).then(|| remote::discover(&actual));
        if let Some(Ok(url)) = &remote {
            project.insert("remote", value(url));
        }
        if !aliases.is_empty() {
            project.insert("aliases", value(aliases.iter().collect::<Array>()));
        }
        table(shared, "projects")?.insert(&name, Item::Table(project));
        if external {
            table(local, "paths")?.insert(&name, value(utf8(&input)?));
        }
        let location = if external {
            " (local.toml 경로 재정의)"
        } else {
            ""
        };
        let mut message = format!("등록: {name}   {kind}   {}{location}", input.display());
        if let Some(remote) = &remote {
            message.push_str(&format!("\n{}", remote_message(remote)));
        }
        Ok(Edit {
            message,
            local_changed: external,
            removal: None,
        })
    })
}

pub fn remove(name: &str, dry: bool) -> Result<()> {
    let dir = catalog::config_dir()?;
    change(dry, |catalog, shared, local| {
        let (name, _) = catalog.lookup(name)?;
        let removal = server::removal(catalog, &dir, name, dry)?;
        table(shared, "projects")?.remove(name);
        let mut changed = false;
        for section in ["paths", "legacy_paths"] {
            if let Some(entries) = local.get_mut(section).and_then(Item::as_table_like_mut) {
                let id = entries
                    .iter()
                    .find(|(id, _)| id.to_lowercase() == name.to_lowercase())
                    .map(|(id, _)| id.to_owned());
                if let Some(id) = id {
                    entries.remove(&id);
                    changed = true;
                }
            }
        }
        let mut message = format!(
            "등록 해제: {name}   {} (프로젝트 파일 보존)",
            catalog.path(name).display()
        );
        for detail in removal.details() {
            message += &format!("\n  {detail}");
        }
        Ok(Edit {
            message,
            local_changed: changed,
            removal: Some(removal),
        })
    })
}
