use super::{Report, Result, call, catalog, project};
use crate::cli::{Orca, OrcaTarget};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Deserialize)]
struct Envelope<T> {
    ok: bool,
    result: Option<T>,
}

fn request<T: DeserializeOwned>(args: &[&str]) -> Result<T> {
    let mut args = args.to_vec();
    args.extend(["--environment", "local", "--json"]);
    let out = call("orca", &args)?;
    let unavailable = || {
        Report::new(
            1,
            "orca_unavailable",
            "로컬 Orca가 요청을 처리하지 못했습니다. Orca 실행 상태와 CLI 버전을 확인하세요.",
        )
    };
    if !out.status.success() {
        return Err(unavailable());
    }
    let envelope: Envelope<T> =
        serde_json::from_slice(&out.stdout).map_err(|_| Report::invalid())?;
    if !envelope.ok {
        return Err(unavailable());
    }
    envelope.result.ok_or_else(Report::invalid)
}

#[derive(Deserialize)]
struct Repos {
    repos: Vec<Repo>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repo {
    id: String,
    path: String,
    display_name: String,
    kind: String,
    hidden_at: Option<u64>,
}
impl Repo {
    fn summary(&self) -> Value {
        json!({"id":self.id,"path":self.path,"name":self.display_name,"hidden":self.hidden_at.is_some(),"kind":self.kind})
    }
}

// Canonicalize existing aliases/junctions. Keep missing historical paths comparable.
fn path_key(path: &Path) -> Option<String> {
    if !path.is_absolute() || crate::safe_fs::local_path(path).is_err() {
        return None;
    }
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.components().collect());
    let value = resolved.to_str()?;
    #[cfg(windows)]
    {
        let plain = value.strip_prefix(r"\\?\").unwrap_or(value);
        Some(
            plain
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_lowercase(),
        )
    }
    #[cfg(not(windows))]
    {
        Some(value.to_owned())
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn select_repo(target: &OrcaTarget) -> Result<Repo> {
    if target.repo_id.as_deref().is_some_and(|id| !valid_id(id)) {
        return Err(Report::new(
            2,
            "invalid_repo_id",
            "후보 목록의 등록 ID를 지정하세요.",
        ));
    }
    let catalog = catalog()?;
    let (name, p) = project(&catalog, &target.project)?;
    let path = catalog.path(name);
    let actual = path_key(path);
    let legacy: Vec<_> = catalog
        .legacy
        .get(name)
        .into_iter()
        .flatten()
        .filter_map(|p| path_key(p))
        .collect();
    let mut candidates = vec![];
    let result: Repos = request(&["repo", "list"])?;
    for r in result.repos {
        let registered = Path::new(&r.path);
        let key = path_key(registered);
        let exact = actual.is_some() && actual == key;
        let related = |s: &str| {
            s.eq_ignore_ascii_case(name)
                || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(s))
                || path
                    .file_name()
                    .and_then(|v| v.to_str())
                    .is_some_and(|v| s.eq_ignore_ascii_case(v))
        };
        if exact
            || key.is_some_and(|k| legacy.contains(&k))
            || related(&r.display_name)
            || registered
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(related)
        {
            if !valid_id(&r.id) {
                return Err(Report::invalid());
            }
            candidates.push((exact, r));
        }
    }
    let selectable = |(exact, r): &(bool, Repo)| match &target.repo_id {
        Some(id) => r.id == *id,
        None => *exact && r.hidden_at.is_none(),
    };
    if candidates.iter().filter(|r| selectable(r)).count() == 1 {
        return Ok(candidates.into_iter().find(selectable).unwrap().1);
    }
    let report = if candidates.is_empty() {
        Report::new(
            1,
            "unregistered",
            "이 프로젝트에 해당하는 Orca 등록이 없습니다.",
        )
    } else if target.repo_id.is_some() {
        Report::new(
            2,
            "invalid_repo_id",
            "프로젝트 후보에 일치하는 고유 등록 ID를 지정하세요. --repo-id <ID>를 사용하세요.",
        )
    } else {
        Report::new(
            2,
            "selection_required",
            "현재 경로에 대응하는 표시 중인 등록을 하나로 정할 수 없습니다. 경로와 숨김 여부를 확인한 뒤 --repo-id <ID>로 선택하세요.",
        )
    };
    Err(report.with(json!({"project":name,"path":path,"candidates":candidates.iter().map(|(_,r)| r.summary()).collect::<Vec<_>>()})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listing {
    worktrees: Vec<Workspace>,
    truncated: bool,
    host_scope: HostScope,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostScope {
    omitted_host_ids: Vec<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Workspace {
    id: String,
    repo_id: String,
    host_id: String,
    path: String,
    branch: Option<String>,
}
impl Workspace {
    fn matches(&self, selector: &str) -> bool {
        self.id == selector
            || self
                .branch
                .as_deref()
                .is_some_and(|s| s == selector || s.strip_prefix("refs/heads/") == Some(selector))
            || path_key(Path::new(selector))
                .is_some_and(|p| path_key(Path::new(&self.path)) == Some(p))
    }
}

pub fn run(command: Orca) -> Report {
    query(command).unwrap_or_else(|err| err)
}

fn query(command: Orca) -> Result<Report> {
    let target = match &command {
        Orca::Doctor => {
            let r: Repos = request(&["repo", "list"])?;
            return Ok(Report::new(
                0,
                "available",
                "로컬 Orca CLI와 등록 목록 조회가 정상입니다.",
            )
            .with(json!({"registrations":r.repos.len()})));
        }
        Orca::Status(t) | Orca::Workspaces(t) | Orca::Activate { target: t, .. } => t,
    };
    if let Orca::Activate { workspace, .. } = &command
        && (workspace.trim().is_empty()
            || workspace.len() > 32768
            || workspace.chars().any(char::is_control))
    {
        return Err(Report::new(
            2,
            "invalid_workspace",
            "작업 공간 ID, 경로 또는 브랜치를 지정하세요.",
        ));
    }
    let repo = select_repo(target)?;
    if matches!(command, Orca::Status(_)) {
        return Ok(Report::new(0, "registered", "선택한 Orca 등록입니다.").with(repo.summary()));
    }
    let listing: Listing = request(&[
        "worktree",
        "list",
        "--repo",
        &format!("id:{}", repo.id),
        "--limit",
        "1000",
    ])?;
    let partial = listing.truncated
        || listing
            .host_scope
            .omitted_host_ids
            .iter()
            .any(|s| s == "local");
    let mut workspaces = vec![];
    for w in listing.worktrees {
        if w.host_id != "local" {
            continue;
        }
        if w.repo_id != repo.id
            || !w.id.starts_with(&format!("{}::", repo.id))
            || w.id.chars().any(char::is_control)
        {
            return Err(Report::invalid());
        }
        workspaces.push(w);
    }
    let list = || json!({"registration":repo.summary(),"workspaces":workspaces,"partial":partial});
    if partial {
        return Err(Report::new(
            1,
            "partial",
            "작업 공간 목록이 일부만 반환됐습니다. Orca에서 전체 목록을 확인하세요.",
        )
        .with(list()));
    }
    let Orca::Activate {
        workspace, mode, ..
    } = command
    else {
        let r = if workspaces.is_empty() {
            Report::new(0, "empty", "연결된 로컬 작업 공간이 없습니다.")
        } else {
            Report::new(
                0,
                "ok",
                "로컬 작업 공간과 브랜치입니다. ID를 activate에 사용할 수 있습니다.",
            )
        };
        return Ok(r.with(list()));
    };
    if repo.kind == "folder" {
        return Err(Report::new(
            1,
            "unsupported_workspace",
            "폴더 작업 공간은 Orca 사이드바에서 열어 주세요.",
        ));
    }
    let mut found = workspaces.iter().filter(|w| w.matches(&workspace));
    let Some(w) = found.next() else {
        return Err(Report::new(
            2,
            "workspace_not_found",
            "이 등록에서 작업 공간을 찾을 수 없습니다. workspaces에 표시된 ID를 지정하세요.",
        )
        .with(list()));
    };
    if found.next().is_some() {
        return Err(Report::new(
            2,
            "selection_required",
            "여러 작업 공간이 일치합니다. workspaces 목록의 전체 ID로 선택하세요.",
        )
        .with(list()));
    }
    let data = json!({"registration":repo.summary(),"workspace":w});
    if !mode.apply {
        return Ok(Report::new(
            0,
            "preview",
            "활성화 미리보기입니다. 이 작업 공간을 열려면 --apply를 붙이세요.",
        )
        .with(data));
    }
    let _: Value = request(&[
        "worktree",
        "activate",
        "--worktree",
        &format!("id:{}", w.id),
    ])
    .map_err(|mut err| {
        err.message.push_str(" 화면 상태는 Orca에서 확인하세요.");
        err
    })?;
    Ok(Report::new(
        0,
        "requested",
        "Orca가 활성화 요청을 접수했습니다. 실제 화면 전환은 Orca에서 확인하세요.",
    )
    .with(data))
}
