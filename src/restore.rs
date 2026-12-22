use crate::{
    Error, Result,
    catalog::{self, Catalog, Kind},
    cli::RestoreOptions,
    edit, remote, safe_fs,
};
use serde::Serialize;
use std::path::Path;

#[derive(Serialize)]
pub struct Action {
    pub project: Option<String>,
    pub status: &'static str,
    pub message: String,
}
impl Action {
    fn new(name: Option<&str>, result: Result<(&'static str, String)>) -> Self {
        let (status, message) = result.unwrap_or_else(|e| ("failed", e.message));
        Self {
            project: name.map(str::to_owned),
            status,
            message,
        }
    }
    pub fn print(&self) {
        println!(
            "[{}] {}  {}",
            self.status,
            self.project.as_deref().unwrap_or("공통"),
            self.message
        );
    }
}

fn ensure_root(catalog: &Catalog, apply: bool) -> Result<(&'static str, String)> {
    let path = &catalog.root;
    safe_fs::local_path(path)?;
    if safe_fs::inspect(path)?.is_some() {
        safe_fs::directory(path, false)?;
        return Ok(("skipped", "개발 루트가 있습니다.".into()));
    }
    safe_fs::outside_repo(path)?;
    safe_fs::directory(path, apply)?;
    Ok((
        if apply { "applied" } else { "planned" },
        format!("개발 루트 생성 {}", path.display()),
    ))
}

fn restore_one(
    catalog: &Catalog,
    name: &str,
    mirror: Option<&Path>,
    apply: bool,
) -> Result<(&'static str, String)> {
    let p = &catalog.projects[name];
    if p.kind == Kind::Workspace {
        return Ok((
            "skipped",
            "작업 공간은 소속 저장소에서 복원하거나 파일을 직접 준비하세요.".into(),
        ));
    }
    let path = catalog.path(name);
    safe_fs::local_path(path)?;
    if let Some(m) = safe_fs::inspect(path)? {
        if m.is_dir() && remote::repo_config(path)?.is_some() {
            return Ok(("skipped", format!("기존 저장소 보존 {}", path.display())));
        }
        return Err(Error::run(format!(
            "경로 충돌. 기존 파일 또는 폴더를 보존했습니다: {}",
            path.display()
        )));
    }
    let Some(url) = &p.remote else {
        return Ok((
            "skipped",
            "복제 정보 없음. 저장소가 있는 PC에서 dev doctor --fix --apply로 추가하거나 projects.toml의 remote에 HTTPS 주소를 지정하세요.".into(),
        ));
    };
    let config = catalog::config_dir()?;
    if !path.starts_with(&catalog.root)
        || safe_fs::key(path) == safe_fs::key(&catalog.root)
        || safe_fs::under(path, &config)
        || safe_fs::under(&config, path)
    {
        return Err(Error::run(
            "개발 루트 하위의 독립된 프로젝트 경로를 지정하세요.",
        ));
    }
    for other in catalog.projects.keys().filter(|n| n.as_str() != name) {
        let other_path = catalog.path(other);
        if safe_fs::under(path, other_path)
            || (catalog.projects[other].kind == Kind::Repo && safe_fs::under(other_path, path))
        {
            return Err(Error::run("다른 등록 경로와 겹쳐 복제를 중단했습니다."));
        }
    }
    let parent = path
        .parent()
        .ok_or_else(|| Error::run("상위 디렉터리가 필요합니다."))?;
    safe_fs::outside_repo(path)?;
    let local = remote::source(url, mirror)?;
    remote::git()?;
    let message = format!(
        "{} → {}",
        local
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| url.clone()),
        path.display()
    );
    if !apply {
        return Ok(("planned", message));
    }
    safe_fs::directory(parent, true)?;
    let stage = tempfile::Builder::new()
        .prefix(".dev-clone-")
        .tempdir_in(parent)
        .map_err(safe_fs::error)?;
    let repo = remote::clone_into(url, mirror, stage.path())?;
    safe_fs::inspect(path)?;
    safe_fs::outside_repo(path)?;
    safe_fs::move_new(&repo, path)?;
    Ok(("applied", message))
}

pub fn actions(
    catalog: &Catalog,
    name: Option<&str>,
    mirror: Option<&Path>,
    apply: bool,
    root: bool,
) -> Result<Vec<Action>> {
    let filter = name
        .map(|s| catalog.lookup(s).map(|(key, _)| key))
        .transpose()?;
    let mut actions = Vec::new();
    if root {
        actions.push(Action::new(None, ensure_root(catalog, apply)));
    }
    for key in catalog
        .projects
        .keys()
        .filter(|k| filter.is_none_or(|f| f == k.as_str()))
    {
        actions.push(Action::new(
            Some(key),
            restore_one(catalog, key, mirror, apply),
        ));
    }
    Ok(actions)
}

// Fill in clone addresses for existing checkouts registered without one.
pub fn remotes(catalog: &Catalog, filter: Option<&str>, apply: bool) -> Result<Vec<Action>> {
    let mut actions = Vec::new();
    let mut found = Vec::new();
    for (name, p) in &catalog.projects {
        if filter.is_some_and(|f| f != name)
            || p.kind != Kind::Repo
            || p.remote.is_some()
            || !catalog.path(name).is_dir()
        {
            continue;
        }
        let (status, message) = match remote::discover(catalog.path(name)) {
            Ok(url) => {
                let message = format!("복제 정보 추가 {url}");
                found.push((name.as_str(), url));
                (if apply { "applied" } else { "planned" }, message)
            }
            Err(reason) => ("skipped", edit::remote_message(&Err(reason))),
        };
        actions.push(Action::new(Some(name), Ok((status, message))));
    }
    if apply && !found.is_empty() {
        edit::add_remotes(&found)?;
    }
    Ok(actions)
}

pub fn clone_projects(name: Option<&str>, options: &RestoreOptions) -> Result<u8> {
    safe_fs::config(&catalog::config_dir()?)?;
    let actions = actions(
        &Catalog::load()?,
        name,
        options.mirror_dir.as_deref(),
        options.mode.apply,
        false,
    )?;
    for a in &actions {
        a.print();
    }
    Ok(u8::from(actions.iter().any(|a| a.status == "failed")))
}
