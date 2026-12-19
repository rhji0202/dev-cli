use super::{Repo, execute, predicate};
use crate::{Error, Result, status};

type Outcome = (bool, String);

fn skip(reason: impl std::fmt::Display) -> Outcome {
    (true, format!("[건너뜀] {reason}"))
}

fn blocked(repo: &Repo<'_>, state: &status::Summary<'_>) -> Result<Option<Outcome>> {
    if let Some(reason) = repo.protected(state)? {
        return Ok(Some(skip(reason)));
    }
    let reason = if state.branch == b"(detached)" {
        "detached HEAD"
    } else if state.oid == b"(initial)" {
        "최초 커밋 전"
    } else if state.upstream.is_none() {
        "upstream 없음"
    } else if state.divergence.is_none() {
        "upstream 참조 없음 또는 비교 불가"
    } else {
        let counts = std::str::from_utf8(state.divergence.unwrap())
            .ok()
            .and_then(|s| s.strip_prefix('+'))
            .and_then(|s| s.split_once(" -"))
            .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)))
            .ok_or_else(|| Error::run("ahead/behind를 확인할 수 없습니다."))?;
        match counts {
            (0, _) => return Ok(None),
            (_, 0) => "로컬 커밋 보존",
            _ => "분기된 브랜치 보존",
        }
    };
    Ok(Some(skip(reason)))
}

#[derive(PartialEq)]
struct Tracking {
    upstream: String,
    remote: String,
    source: String,
}

fn tracking(repo: &Repo<'_>, branch: &str) -> Result<Tracking> {
    let line = repo.line(&[
        "for-each-ref",
        "--format=%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)",
        "--",
        &format!("refs/heads/{branch}"),
    ])?;
    let fields: Vec<_> = line.split('\0').collect();
    let [upstream, remote, source] = fields.as_slice() else {
        return Err(Error::run("upstream 설정을 확인하세요."));
    };
    if !source.starts_with("refs/heads/")
        || (*remote != "."
            && (!upstream.starts_with("refs/remotes/")
                || remote.starts_with('-')
                || !repo.line(&["remote"])?.lines().any(|r| r == *remote)))
        || (*remote == "." && upstream != source)
    {
        return Err(Error::run(
            "로컬 브랜치 또는 원격 추적 브랜치 설정이 필요합니다.",
        ));
    }
    repo.bytes(&["check-ref-format", source])?;
    repo.bytes(&["check-ref-format", upstream])?;
    if predicate(
        repo.command().args(["symbolic-ref", "--quiet", upstream]),
        "upstream 참조 확인",
    )? {
        return Err(Error::run(
            "다른 참조를 가리키는 symbolic upstream은 보존합니다.",
        ));
    }
    Ok(Tracking {
        upstream: upstream.to_string(),
        remote: remote.to_string(),
        source: source.to_string(),
    })
}

fn ancestor(repo: &Repo<'_>, from: &str, to: &str) -> Result<bool> {
    predicate(
        repo.command()
            .args(["merge-base", "--is-ancestor", from, to]),
        "커밋 이력 확인",
    )
}

// An unforced fetch can download the commit but reject a rewritten tracking
// ref. Git's porcelain record identifies that case without parsing stderr.
fn rejected_history(repo: &Repo<'_>, upstream: &str, output: &[u8]) -> Result<Option<Outcome>> {
    let text = std::str::from_utf8(output).unwrap_or_default();
    let fields: Vec<_> = text.split_ascii_whitespace().collect();
    let ["!", old, new, reference] = fields.as_slice() else {
        return Ok(None);
    };
    if *reference != upstream
        || ![old, new]
            .iter()
            .all(|oid| matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()))
        || ancestor(repo, old, new)?
    {
        return Ok(None);
    }
    let reason = if ancestor(repo, new, "HEAD")? {
        "원격 이력 변경, 로컬 커밋 보존"
    } else if ancestor(repo, "HEAD", new)? {
        "원격 이력 변경, 기존 추적 참조 보존"
    } else {
        "원격 이력 변경, 분기된 브랜치 보존"
    };
    Ok(Some(skip(reason)))
}

pub(super) fn run(repo: &Repo<'_>, apply: bool) -> Result<Outcome> {
    let _guard = repo.mutation_lock(apply)?;
    let records = repo.records(false)?;
    let before = status::parse(&records).map_err(Error::run)?;
    if let Some(reason) = blocked(repo, &before)? {
        return Ok(reason);
    }
    let branch = std::str::from_utf8(before.branch)
        .map_err(|_| Error::run("UTF-8 브랜치 이름이 필요합니다."))?;
    repo.valid_branch(branch)?;
    let target = tracking(repo, branch)?;
    if !apply {
        return Ok((
            false,
            format!(
                "[미리보기] {branch} ← {}: fetch 후 fast-forward 여부 확인",
                target.upstream
            ),
        ));
    }
    // Ignore configured fetch destinations. Only this tracking ref may be updated.
    let mut fetch = repo.command();
    let protocols =
        std::env::var("GIT_ALLOW_PROTOCOL").unwrap_or_else(|_| "file:https:http:ssh:git".into());
    let spec = if target.remote == "." {
        target.source.clone()
    } else {
        format!("{}:{}", target.source, target.upstream)
    };
    fetch.env("GIT_ALLOW_PROTOCOL", protocols).args([
        "fetch",
        "--porcelain",
        "--no-tags",
        "--no-prune",
        "--no-prune-tags",
        "--no-recurse-submodules",
        "--no-write-fetch-head",
        "--refmap=",
        "--",
        &target.remote,
        &spec,
    ]);
    let result = crate::platform::capture_streams(
        &mut fetch,
        std::time::Duration::from_secs(120),
        usize::MAX,
        0,
    )
    .map_err(Error::run)?;
    if !result.status.success() {
        if let Some(outcome) = rejected_history(repo, &target.upstream, &result.stdout)? {
            return Ok(outcome);
        }
        return Err(Error::run(format!("git fetch 실패 ({})", result.status)));
    }

    let records = repo.records(false)?;
    let after = status::parse(&records).map_err(Error::run)?;
    if before.branch != after.branch || before.oid != after.oid || tracking(repo, branch)? != target
    {
        return Err(Error::run(
            "fetch 도중 HEAD 또는 upstream이 변경되어 중단했습니다.",
        ));
    }
    if let Some(reason) = blocked(repo, &after)? {
        return Ok(reason);
    }
    let oid = repo.line(&[
        "rev-parse",
        "--verify",
        &format!("{}^{{commit}}", target.upstream),
    ])?;
    if oid.as_bytes() == after.oid {
        return Ok((false, format!("[최신] {branch}")));
    }
    if !ancestor(repo, "HEAD", &oid)? {
        return Ok(skip("fast-forward 불가"));
    }
    execute(
        repo.command().args([
            "-c",
            &format!("branch.{branch}.mergeOptions="),
            "merge",
            "--ff-only",
            "--no-autostash",
            "--no-overwrite-ignore",
            "--",
            &oid,
        ]),
        "merge --ff-only (작업 파일 충돌 또는 Git 상태 확인)",
    )?;
    Ok((false, format!("[갱신] {branch} fast-forward")))
}
