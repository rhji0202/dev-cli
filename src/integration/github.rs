use super::{Report, Result, call, catalog, project};
use crate::{catalog::Kind, cli::Github, platform::Captured, remote};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn repository(raw: &str) -> Option<String> {
    let (host, path) = if let Some(rest) = raw.strip_prefix("git@") {
        rest.split_once(':')?
    } else {
        raw.strip_prefix("https://")
            .or_else(|| raw.strip_prefix("ssh://git@"))?
            .split_once('/')?
    };
    let (owner, name) = path.trim_end_matches('/').split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    if !host.eq_ignore_ascii_case("github.com")
        || raw.len() > 2048
        || owner.is_empty()
        || owner.starts_with('-')
        || owner.ends_with('-')
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || name.is_empty()
        || matches!(name, "." | "..")
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    {
        return None;
    }
    Some(format!("github.com/{owner}/{name}"))
}

fn failure(out: &Captured, auth_status: bool) -> Report {
    let mut msg = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
    if auth_status {
        msg.push_str(&String::from_utf8_lossy(&out.stdout).to_ascii_lowercase());
    }
    if out.status.code() == Some(4)
        || [
            "gh auth login",
            "not logged",
            "authentication required",
            "bad credentials",
            "http 401",
            "token is invalid",
            "failed to log in",
        ]
        .iter()
        .any(|s| msg.contains(s))
    {
        Report::new(
            1,
            "unauthenticated",
            "GitHub 인증이 필요합니다. gh auth status --hostname github.com으로 확인하세요.",
        )
    } else if msg.contains("could not resolve to a pullrequest")
        || msg.contains("no pull requests found")
        || msg.contains("pull request not found")
    {
        Report::new(1, "pr_not_found", "지정한 번호의 PR을 찾을 수 없습니다.")
    } else if [
        "http 403",
        "http 404",
        "forbidden",
        "permission",
        "could not resolve to a repository",
        "not accessible",
        "access denied",
    ]
    .iter()
    .any(|s| msg.contains(s))
    {
        Report::new(
            1,
            "inaccessible",
            "저장소에 접근할 수 없습니다. 저장소 경로와 활성 계정 권한을 확인하세요.",
        )
    } else {
        Report::new(
            1,
            "github_error",
            "GitHub 조회에 실패했습니다. 네트워크와 gh 버전을 확인하세요.",
        )
    }
}

fn decode<T: DeserializeOwned>(out: &Captured) -> Result<T> {
    serde_json::from_slice(&out.stdout).map_err(|_| Report::invalid())
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DefaultBranch {
    name: String,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Repo {
    name_with_owner: String,
    visibility: String,
    default_branch_ref: Option<DefaultBranch>,
}
#[derive(Deserialize, Serialize)]
struct Item {
    number: u64,
    title: String,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PullRequest {
    number: u64,
    title: String,
    state: String,
    base_ref_name: String,
    head_ref_name: String,
    is_draft: bool,
}
#[derive(Deserialize, Serialize)]
struct Check {
    name: String,
    bucket: String,
    state: String,
}

fn checks(target: &str, number: u32) -> Result<Report> {
    let out = call(
        "gh",
        &[
            "pr",
            "checks",
            &number.to_string(),
            "--repo",
            target,
            "--json",
            "name,state,bucket",
        ],
    )?;
    let no_checks = String::from_utf8_lossy(&out.stderr)
        .to_ascii_lowercase()
        .contains("no checks reported");
    let checks: Vec<Check> = if (out.status.code() == Some(1) && no_checks)
        || (out.status.code() == Some(8) && out.stdout.is_empty())
    {
        vec![]
    } else if matches!(out.status.code(), Some(0 | 1 | 8)) {
        decode(&out).map_err(|err| {
            if out.status.success() {
                err
            } else {
                failure(&out, false)
            }
        })?
    } else {
        return Err(failure(&out, false));
    };
    if checks.iter().any(|c| {
        !matches!(
            c.bucket.as_str(),
            "pass" | "skipping" | "fail" | "cancel" | "pending"
        )
    }) {
        return Err(Report::invalid());
    }
    let r = if checks
        .iter()
        .any(|c| matches!(c.bucket.as_str(), "fail" | "cancel"))
    {
        Report::new(1, "ci_failed", "실패하거나 취소된 CI 검사가 있습니다.")
    } else if checks.iter().any(|c| c.bucket == "pending") || out.status.code() == Some(8) {
        Report::new(
            0,
            "ci_pending",
            "진행 중이거나 대기 중인 CI 검사가 있습니다.",
        )
    } else if !out.status.success() && !no_checks {
        return Err(failure(&out, false));
    } else if checks.is_empty() {
        Report::new(0, "empty", "보고된 CI 검사가 없습니다.")
    } else {
        Report::new(0, "ci_complete", "CI 검사가 끝났습니다.")
    };
    Ok(r.with(json!({"repository":target,"number":number,"checks":checks})))
}

pub fn run(command: Github) -> Report {
    query(command).unwrap_or_else(|err| err)
}

fn query(command: Github) -> Result<Report> {
    let key = match &command {
        Github::Doctor => {
            let out = call(
                "gh",
                &["auth", "status", "--active", "--hostname", "github.com"],
            )?;
            if out.status.success() {
                return Ok(Report::new(
                    0,
                    "authenticated",
                    "GitHub CLI가 github.com의 활성 계정 인증을 확인했습니다.",
                ));
            }
            return Err(failure(&out, true));
        }
        Github::Repo { project }
        | Github::Prs { project }
        | Github::Issues { project }
        | Github::Pr { project, .. }
        | Github::Checks { project, .. } => project,
    };
    let catalog = catalog()?;
    let (name, p) = project(&catalog, key)?;
    if p.kind != Kind::Repo {
        return Err(Report::new(
            2,
            "not_repo",
            "Git 저장소 프로젝트를 선택하세요.",
        ));
    }
    let git =
        remote::git().map_err(|_| Report::new(1, "git_missing", "Git 실행 파일을 확인하세요."))?;
    let origin = remote::origin(catalog.path(name), &git)
        .map_err(|_| {
            Report::new(
                1,
                "origin_error",
                "로컬 Git 설정을 안전하게 읽을 수 없습니다.",
            )
        })?
        .ok_or_else(|| Report::new(1, "origin_missing", "로컬 저장소 또는 origin이 없습니다."))?;
    let target = repository(&origin).ok_or_else(|| {
        Report::new(
            1,
            "unsupported_origin",
            "자격 증명 없는 github.com HTTPS 또는 Git SSH origin 하나가 필요합니다.",
        )
    })?;
    if let Github::Checks { number, .. } = command {
        return checks(&target, number.get());
    }
    let number_text;
    let args: Vec<&str> = match command {
        Github::Repo { .. } => vec![
            "repo",
            "view",
            &target,
            "--json",
            "nameWithOwner,visibility,defaultBranchRef",
        ],
        Github::Prs { .. } => vec![
            "pr",
            "list",
            "--repo",
            &target,
            "--state",
            "open",
            "--limit",
            "100",
            "--json",
            "number,title",
        ],
        Github::Issues { .. } => vec![
            "issue",
            "list",
            "--repo",
            &target,
            "--state",
            "open",
            "--limit",
            "100",
            "--json",
            "number,title",
        ],
        Github::Pr { number, .. } => {
            number_text = number.to_string();
            vec![
                "pr",
                "view",
                &number_text,
                "--repo",
                &target,
                "--json",
                "number,title,state,isDraft,baseRefName,headRefName",
            ]
        }
        _ => unreachable!(),
    };
    let out = call("gh", &args)?;
    if !out.status.success() {
        return Err(failure(&out, false));
    }
    let (key, value, message) = match command {
        Github::Repo { .. } => (
            "repo",
            json!(decode::<Repo>(&out)?),
            "GitHub 저장소 정보입니다.",
        ),
        Github::Pr { number, .. } => {
            let pr: PullRequest = decode(&out)?;
            if pr.number != u64::from(number.get()) {
                return Err(Report::invalid());
            }
            ("pr", json!(pr), "선택한 PR의 상태와 브랜치입니다.")
        }
        Github::Prs { .. } => (
            "prs",
            json!(decode::<Vec<Item>>(&out)?),
            "열린 PR 목록입니다.",
        ),
        _ => (
            "issues",
            json!(decode::<Vec<Item>>(&out)?),
            "열린 이슈 목록입니다.",
        ),
    };
    let result = if matches!(&value,Value::Array(v) if v.is_empty()) {
        Report::new(0, "empty", "조건에 맞는 항목이 없습니다.")
    } else {
        Report::new(0, "ok", message)
    };
    Ok(result.with(json!({"repository":target,(key):value})))
}
