use crate::{
    Error, Result,
    catalog::{self, Catalog, Kind},
    platform, storage,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    servers: BTreeMap<String, Entry>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    program: String,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<PathBuf>,
    port: Option<u16>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Plan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub port: Option<u16>,
    pub auto: bool,
}

fn inferred(dir: &Path) -> Result<Entry> {
    let hint = |reason: &str| {
        Error::config(format!(
            "{reason} servers.toml에 실행 구성을 지정할 수 있습니다."
        ))
    };
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(dir.join("package.json"))
            .map_err(|_| hint("package.json을 읽을 수 없습니다."))?,
    )
    .map_err(|_| hint("package.json의 JSON 형식을 확인하세요."))?;
    if manifest["scripts"]["dev"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err(hint("package.json에 실행할 scripts.dev가 없습니다."));
    }
    let mut managers = Vec::new();
    for (manager, files) in [
        ("npm", &["package-lock.json", "npm-shrinkwrap.json"][..]),
        ("pnpm", &["pnpm-lock.yaml", "pnpm-workspace.yaml"][..]),
        ("yarn", &["yarn.lock"][..]),
        ("bun", &["bun.lock", "bun.lockb"][..]),
    ] {
        for file in files {
            if dir.join(file).try_exists().map_err(crate::safe_fs::error)? {
                managers.push(manager);
                break;
            }
        }
    }
    if let Some(field) = manifest.get("packageManager") {
        let (manager, version) = field
            .as_str()
            .and_then(|s| s.split_once('@'))
            .ok_or_else(|| hint("packageManager를 관리자@버전 형식으로 지정하세요."))?;
        if !matches!(manager, "npm" | "pnpm" | "yarn" | "bun") || version.is_empty() {
            return Err(hint(
                "packageManager에는 npm, pnpm, yarn, bun 중 하나와 버전이 필요합니다.",
            ));
        }
        managers.push(manager);
    }
    let manager = managers.first().copied().unwrap_or("npm");
    if managers.iter().any(|candidate| *candidate != manager) {
        return Err(hint(&format!(
            "패키지 관리자 단서가 충돌합니다 ({}). packageManager와 잠금 파일을 확인하세요.",
            managers.join(", ")
        )));
    }
    Ok(Entry {
        program: manager.into(),
        args: vec!["run".into(), "dev".into()],
        cwd: None,
        port: None,
    })
}

fn configured(catalog: &Catalog, name: &str, text: Option<&str>) -> Result<Option<Entry>> {
    let Some(text) = text else { return Ok(None) };
    let mut settings: Settings = toml::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::config("servers.toml 형식과 필드를 확인하세요."))?;
    if settings
        .servers
        .keys()
        .any(|key| key != name && catalog.owner(key) == Some(name))
    {
        return Err(Error::config(format!(
            "servers.toml의 테이블 키에는 정식 이름 {name}을 사용하세요."
        )));
    }
    Ok(settings.servers.remove(name))
}

pub(super) fn resolve(catalog: &Catalog, name: &str, dir: &Path) -> Result<Plan> {
    let text = storage::device_text(dir, "servers.toml")?;
    resolve_entry(
        catalog,
        name,
        dir,
        configured(catalog, name, text.as_deref())?,
    )
}

fn resolve_entry(
    catalog: &Catalog,
    name: &str,
    dir: &Path,
    settings: Option<Entry>,
) -> Result<Plan> {
    let path = catalog.path(name);
    let kind = catalog.projects[name].kind;
    kind.check(path).map_err(Error::run)?;
    let base = if kind == Kind::Repo {
        path
    } else {
        path.parent()
            .ok_or_else(|| Error::config("작업 공간의 상위 경로가 없습니다."))?
    };
    let auto = settings.is_none();
    let entry = match settings {
        Some(entry) if kind == Kind::Repo || entry.cwd.is_some() => entry,
        None if kind == Kind::Repo => inferred(base)?,
        _ => {
            return Err(Error::config(
                "작업 공간은 servers.toml에 program과 cwd를 지정하세요.",
            ));
        }
    };
    catalog::check_editor(&entry.program)
        .map_err(|_| Error::config("program에 프로그램 이름 또는 절대 경로를 지정하세요."))?;
    if entry.port == Some(0) || entry.args.iter().any(|s| s.contains('\0')) {
        return Err(Error::config(
            "servers.toml의 port(1~65535)와 args를 확인하세요.",
        ));
    }
    let cwd = entry
        .cwd
        .as_deref()
        .map(|p| catalog::device_path(p, Some(base)))
        .transpose()?
        .unwrap_or_else(|| base.to_owned());
    let cwd = fs::canonicalize(cwd).map_err(crate::safe_fs::error)?;
    if !cwd.is_dir() {
        return Err(Error::config("cwd는 기존 디렉터리여야 합니다."));
    }
    let config = fs::canonicalize(dir).map_err(crate::safe_fs::error)?;
    if config.starts_with(&cwd)
        || (kind == Kind::Repo
            && config.starts_with(fs::canonicalize(base).map_err(crate::safe_fs::error)?))
    {
        return Err(Error::config("DEV_CONFIG_DIR를 프로젝트 밖에 두세요."));
    }
    let program = platform::find_tool(&entry.program).map_err(Error::config)?;
    // Batch shims are only used with the two fixed arguments for inferred managers.
    #[cfg(windows)]
    if program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
        && (!auto
            || program
                .to_string_lossy()
                .contains(['%', '!', '^', '&', '|', '<', '>', '"', '\r', '\n']))
    {
        return Err(Error::config(
            "Windows 장치 설정에는 .exe 프로그램을 지정하세요.",
        ));
    }
    Ok(Plan {
        program,
        args: entry.args,
        cwd,
        port: entry.port,
        auto,
    })
}

pub fn config(name: String, command: Option<crate::cli::Config>) -> Result<()> {
    use crate::{cli::Config, edit};
    use toml_edit::{Array, Item, Table, value};
    let command = command.unwrap_or(Config::Show);
    let write = matches!(
        command,
        Config::Set { dry_run: false, .. } | Config::Unset { dry_run: false }
    );
    let dir = catalog::config_dir()?;
    let (catalog, _lock) = storage::device_catalog(&dir, write)?;
    let (name, project) = catalog.lookup(&name)?;
    let original = storage::device_text(&dir, "servers.toml")?;
    let old = configured(&catalog, name, original.as_deref())?;
    if matches!(command, Config::Show) {
        println!(
            "{name} ({})  {}\n출처: {}",
            project.kind,
            catalog.path(name).display(),
            if old.is_some() {
                "servers.toml"
            } else {
                "자동 감지"
            }
        );
        let plan = resolve_entry(&catalog, name, &dir, old)?;
        println!(
            "program: {}\nargs: {:?}\ncwd: {}\nport: {}",
            plan.program.display(),
            plan.args,
            plan.cwd.display(),
            plan.port
                .map_or_else(|| "자동 조회".into(), |p| p.to_string())
        );
        return Ok(());
    }
    let original = original.unwrap_or_default();
    let mut doc = original
        .trim_start_matches('\u{feff}')
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| Error::config("servers.toml 형식을 확인하세요."))?;
    let servers = edit::table(&mut doc, "servers")?;
    match command {
        Config::Set {
            program,
            args,
            cwd,
            port,
            ..
        } => {
            let entry = Entry {
                program,
                args,
                cwd,
                port,
            };
            resolve_entry(&catalog, name, &dir, Some(entry.clone()))?;
            let mut table = Table::new();
            table.insert("program", value(entry.program));
            table.insert("args", value(entry.args.iter().collect::<Array>()));
            if let Some(cwd) = entry.cwd {
                table.insert(
                    "cwd",
                    value(
                        cwd.to_str()
                            .ok_or_else(|| Error::config("UTF-8 cwd가 필요합니다."))?,
                    ),
                );
            }
            if let Some(port) = port {
                table.insert("port", value(i64::from(port)));
            }
            servers.insert(name, Item::Table(table));
        }
        Config::Unset { .. } => {
            if servers.remove(name).is_none() {
                return Err(Error::config("해제할 장치 설정이 없습니다."));
            }
        }
        Config::Show => unreachable!(),
    }
    let rendered = edit::render(&doc, &original);
    configured(&catalog, name, Some(&rendered))?;
    if write {
        storage::save_device(&dir, "servers.toml", &rendered)?;
    }
    println!(
        "{}{name}: servers.toml 설정 변경",
        if write { "" } else { "[dry-run] " }
    );
    Ok(())
}
