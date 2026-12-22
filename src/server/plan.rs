use crate::{
    Error, Result,
    catalog::{self, Catalog, Kind},
    environment::{self, Variables},
    platform, storage,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const STARTUP: u64 = 20;
pub(super) const FILE: &str = "servers.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    servers: BTreeMap<String, Entry>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    project: Option<String>,
    program: Option<String>,
    compose: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<PathBuf>,
    port: Option<u16>,
    startup_timeout: Option<u16>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Plan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub port: Option<u16>,
    pub startup: u64,
    pub auto: bool,
    /// A docker compose service run from `cwd`; `program` is then the docker CLI.
    pub compose: Option<String>,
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
        project: None,
        program: Some(manager.into()),
        compose: None,
        args: vec!["run".into(), "dev".into()],
        cwd: None,
        port: None,
        startup_timeout: None,
    })
}

fn parse(text: Option<&str>) -> Result<BTreeMap<String, Entry>> {
    let Some(text) = text else {
        return Ok(BTreeMap::new());
    };
    let settings: Settings = toml::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::config("servers.toml 형식과 필드를 확인하세요."))?;
    let mut keys = BTreeSet::new();
    if settings
        .servers
        .keys()
        .any(|k| !keys.insert(k.to_lowercase()))
    {
        return Err(Error::config(
            "servers.toml에 대소문자만 다른 서버 이름이 있습니다.",
        ));
    }
    Ok(settings.servers)
}

// A server is a project's default server or a named server with a `project` field.
fn configured(
    catalog: &Catalog,
    name: &str,
    text: Option<&str>,
) -> Result<(String, Option<Entry>)> {
    let mut servers = parse(text)?;
    if servers
        .keys()
        .any(|key| key != name && catalog.owner(key) == Some(name))
    {
        return Err(Error::config(format!(
            "servers.toml의 테이블 키에는 정식 이름 {name}을 사용하세요."
        )));
    }
    let entry = servers.remove(name);
    let default = catalog.owner(name) == Some(name);
    let project = match entry.as_ref().and_then(|e| e.project.as_deref()) {
        Some(p) if catalog.owner(p) != Some(p) || (default && p != name) => {
            return Err(Error::config(format!(
                "servers.toml {name}의 project에는 다른 등록 프로젝트의 정식 이름을 지정하세요."
            )));
        }
        Some(p) => p.to_owned(),
        None if default => name.to_owned(),
        None if entry.is_some() => {
            return Err(Error::config(format!(
                "servers.toml {name}에 소속 project를 지정하세요."
            )));
        }
        None => catalog.lookup(name).map(|(key, _)| key.to_owned())?,
    };
    Ok((project, entry))
}

/// Resolves a project name or alias, or a named server, to its canonical server name.
pub fn find(catalog: &Catalog, dir: &Path, value: &str) -> Result<String> {
    match catalog.lookup(value) {
        Ok((key, _)) => Ok(key.to_owned()),
        Err(e) => parse(storage::device_text(dir, FILE)?.as_deref())?
            .into_iter()
            .find(|(key, entry)| {
                entry.project.is_some() && key.to_lowercase() == value.to_lowercase()
            })
            .map(|(key, _)| key)
            .ok_or(e),
    }
}

/// The project's servers in start order: compose services, its own server, then named servers.
pub(super) fn project_servers(catalog: &Catalog, dir: &Path, project: &str) -> Result<Vec<String>> {
    let compose = compose_servers(dir)?;
    let mut names: Vec<_> = named(catalog, dir)?
        .into_iter()
        .filter(|(_, owner)| owner == project)
        .map(|(server, _)| server)
        .chain(Some(project.to_owned()))
        .collect();
    names.sort_by_key(|name| (!compose.contains(name), name != project, name.clone()));
    Ok(names)
}

/// The project of an additional server and the project variables the server receives. A variable
/// set on the server itself wins; key case is ignored, as in env.toml.
pub fn inherited(catalog: &Catalog, dir: &Path, name: &str) -> Result<Option<(String, Variables)>> {
    if catalog.owner(name) == Some(name) {
        return Ok(None);
    }
    let text = storage::device_text(dir, FILE)?;
    let (project, _) = configured(catalog, name, text.as_deref())?;
    let own = environment::variables(dir, name)?;
    let mut variables = environment::variables(dir, &project)?;
    variables.retain(|key, _| !own.keys().any(|k| k.eq_ignore_ascii_case(key)));
    Ok(Some((project, variables)))
}

/// Environment variables a server starts with.
pub(super) fn variables(catalog: &Catalog, dir: &Path, name: &str) -> Result<Variables> {
    let mut variables = environment::variables(dir, name)?;
    if let Some((_, project)) = inherited(catalog, dir, name)? {
        variables.extend(project);
    }
    Ok(variables)
}

/// The project of an additional server with this name, ignoring case.
pub fn server_project(dir: &Path, name: &str) -> Result<Option<String>> {
    Ok(parse(storage::device_text(dir, FILE)?.as_deref())?
        .into_iter()
        .find(|(key, _)| key.to_lowercase() == name.to_lowercase())
        .and_then(|(_, entry)| entry.project))
}

pub(super) struct WithoutProject {
    /// Removed servers.toml entries.
    pub keys: Vec<String>,
    /// Names whose variables and records belong to the project, including its own name.
    pub names: Vec<String>,
    /// servers.toml before and after, if it changes.
    pub text: Option<(String, String)>,
}

/// Plans servers.toml without the project's own and additional servers.
pub(super) fn without_project(
    catalog: &Catalog,
    dir: &Path,
    project: &str,
) -> Result<WithoutProject> {
    let original = storage::device_text(dir, FILE)?;
    let entries = parse(original.as_deref())?;
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let keys: Vec<String> = entries
        .iter()
        .filter(|(key, entry)| same(entry.project.as_deref().unwrap_or(key), project))
        .map(|(key, _)| key.clone())
        .collect();
    // Earlier versions could register a project with the name of another project's server.
    // Variables and records under such a name are left alone.
    let mut names: Vec<_> = keys
        .iter()
        .filter(|key| catalog.owner(key).is_none_or(|owner| owner == project))
        .cloned()
        .collect();
    if !entries.keys().any(|key| same(key, project)) {
        names.push(project.to_owned());
    }
    let text = match original {
        Some(original) if !keys.is_empty() => {
            let mut doc = crate::edit::parse(&original)?;
            let servers = crate::edit::table(&mut doc, "servers")?;
            for key in &keys {
                servers.remove(key);
            }
            let rendered = crate::edit::render(&doc, &original);
            Some((original, rendered))
        }
        _ => None,
    };
    Ok(WithoutProject { keys, names, text })
}

/// Whether a project has no servers.toml entry of its own. With named servers, such a project
/// runs only those: a detected dev script usually starts the same apps again.
pub(super) fn implicit(catalog: &Catalog, dir: &Path, project: &str) -> Result<bool> {
    let text = storage::device_text(dir, FILE)?;
    Ok(matches!(
        configured(catalog, project, text.as_deref()),
        Ok((_, None))
    ))
}

/// Names of servers configured as docker compose services.
pub(super) fn compose_servers(dir: &Path) -> Result<Vec<String>> {
    Ok(parse(storage::device_text(dir, FILE)?.as_deref())?
        .into_iter()
        .filter(|(_, entry)| entry.compose.is_some())
        .map(|(key, _)| key)
        .collect())
}

/// Named servers as (server, project), excluding project default servers.
pub(super) fn named(catalog: &Catalog, dir: &Path) -> Result<Vec<(String, String)>> {
    Ok(parse(storage::device_text(dir, FILE)?.as_deref())?
        .into_iter()
        .filter(|(key, _)| catalog.owner(key).is_none())
        .filter_map(|(key, entry)| Some((key, entry.project?)))
        .collect())
}

pub(super) fn resolve(catalog: &Catalog, name: &str, dir: &Path) -> Result<Plan> {
    let text = storage::device_text(dir, FILE)?;
    let (project, entry) = configured(catalog, name, text.as_deref())?;
    resolve_entry(catalog, &project, dir, entry)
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
    let program = match (&entry.program, &entry.compose) {
        (Some(program), None) => {
            catalog::check_editor(program).map_err(|_| {
                Error::config("program에 프로그램 이름 또는 절대 경로를 지정하세요.")
            })?;
            program.as_str()
        }
        // Service names start alphanumeric, so one is never read as a docker option.
        (None, Some(service))
            if entry.args.is_empty()
                && service.starts_with(|c: char| c.is_ascii_alphanumeric())
                && service
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) =>
        {
            "docker"
        }
        _ => {
            return Err(Error::config(
                "servers.toml에는 program(과 args) 또는 compose 서비스 이름 중 하나만 지정하세요.",
            ));
        }
    };
    if entry.port == Some(0)
        || entry.args.iter().any(|s| s.contains('\0'))
        || entry
            .startup_timeout
            .is_some_and(|s| !(1..=3600).contains(&s))
    {
        return Err(Error::config(
            "servers.toml의 port(1~65535), startup_timeout(1~3600초)과 args를 확인하세요.",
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
    let program = platform::find_tool(program).map_err(Error::config)?;
    // Batch shims are only used with the two fixed arguments for inferred managers
    // or with the fixed compose arguments and a validated service name.
    #[cfg(windows)]
    if program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
        && (!(auto || entry.compose.is_some())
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
        startup: entry.startup_timeout.map_or(STARTUP, u64::from),
        auto,
        compose: entry.compose,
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
    let name = match find(&catalog, &dir, &name) {
        Ok(name) => name,
        Err(_)
            if matches!(
                command,
                Config::Set {
                    project: Some(_),
                    ..
                }
            ) =>
        {
            name
        }
        Err(e) => return Err(e),
    };
    let original = storage::device_text(&dir, FILE)?;
    if matches!(command, Config::Show) {
        let (project, old) = configured(&catalog, &name, original.as_deref())?;
        println!(
            "{name}{} ({})  {}\n출처: {}",
            if project == name {
                String::new()
            } else {
                format!(" [프로젝트 {project}]")
            },
            catalog.projects[&project].kind,
            catalog.path(&project).display(),
            if old.is_some() {
                "servers.toml"
            } else {
                "자동 감지"
            }
        );
        let plan = resolve_entry(&catalog, &project, &dir, old)?;
        match &plan.compose {
            Some(service) => println!("compose: {service}"),
            None => println!("program: {}\nargs: {:?}", plan.program.display(), plan.args),
        }
        println!(
            "cwd: {}\nport: {}\nstartup_timeout: {}초",
            plan.cwd.display(),
            plan.port
                .map_or_else(|| "자동 조회".into(), |p| p.to_string()),
            plan.startup
        );
        return Ok(());
    }
    let default = catalog.owner(&name) == Some(name.as_str());
    let original = original.unwrap_or_default();
    let mut doc = original
        .trim_start_matches('\u{feff}')
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| Error::config("servers.toml 형식을 확인하세요."))?;
    let servers = edit::table(&mut doc, "servers")?;
    match command {
        Config::Set {
            project,
            program,
            args,
            compose,
            cwd,
            port,
            startup_timeout,
            ..
        } => {
            if !catalog::valid_name(&name) {
                return Err(Error::config(format!("잘못된 서버 이름: {name:?}")));
            }
            let owner = match project {
                Some(p) => catalog.lookup(&p)?.0.to_owned(),
                None if default => name.clone(),
                None => parse(Some(&original))?
                    .remove(&name)
                    .and_then(|e| e.project)
                    .ok_or_else(|| Error::config("--project로 소속 프로젝트를 지정하세요."))?,
            };
            if default && owner != name {
                return Err(Error::config(
                    "프로젝트 이름과 같은 서버는 그 프로젝트에 속합니다. 다른 서버 이름을 사용하세요.",
                ));
            }
            let entry = Entry {
                project: (!default).then(|| owner.clone()),
                program,
                compose,
                args,
                cwd,
                port,
                startup_timeout,
            };
            resolve_entry(&catalog, &owner, &dir, Some(entry.clone()))?;
            let mut table = Table::new();
            if let Some(project) = entry.project {
                table.insert("project", value(project));
            }
            if let Some(program) = entry.program {
                table.insert("program", value(program));
                table.insert("args", value(entry.args.iter().collect::<Array>()));
            }
            if let Some(service) = entry.compose {
                table.insert("compose", value(service));
            }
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
            if let Some(seconds) = startup_timeout {
                table.insert("startup_timeout", value(i64::from(seconds)));
            }
            servers.insert(&name, Item::Table(table));
        }
        Config::Unset { .. } => {
            if servers.remove(&name).is_none() {
                return Err(Error::config("해제할 장치 설정이 없습니다."));
            }
        }
        Config::Show => unreachable!(),
    }
    let rendered = edit::render(&doc, &original);
    if default || parse(Some(&rendered))?.contains_key(&name) {
        configured(&catalog, &name, Some(&rendered))?;
    }
    if write {
        storage::save_device(&dir, "servers.toml", &rendered)?;
    }
    println!(
        "{}{name}: servers.toml 설정 변경",
        if write { "" } else { "[dry-run] " }
    );
    Ok(())
}
