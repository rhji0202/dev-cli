use super::{Branch, Repo, change, predicate, worktrees};
use crate::{Error, Result, catalog::Catalog, platform};

pub(super) fn unused(repo: &Repo<'_>, branch: &str) -> Result<()> {
    let full = format!("refs/heads/{branch}");
    for tree in worktrees::entries(repo)? {
        if tree.branch.as_deref() == Some(&full) {
            return Err(Error::run(format!(
                "[보호] {branch} 사용 중: {}",
                tree.path.display()
            )));
        }
    }
    Ok(())
}

pub fn run(command: Branch) -> Result<()> {
    let catalog = Catalog::load()?;
    let git = platform::find_tool("git").map_err(Error::run)?;
    let target = match &command {
        Branch::List { name } => {
            let repo = Repo::named(&catalog, name, &git)?;
            let list = repo.line(&[
                "for-each-ref",
                "--format=%(HEAD) %(refname:lstrip=2)%09%(worktreepath)",
                "refs/heads/",
            ])?;
            println!("로컬 브랜치 (* 현재)\t체크아웃 경로\n{list}");
            return Ok(());
        }
        Branch::Create(t) | Branch::Switch(t) | Branch::Delete(t) => t,
    };
    let repo = Repo::named(&catalog, &target.name, &git)?;
    let _guard = repo.mutation_lock(target.mode.apply)?;
    let name = target.branch.as_str();
    repo.valid_branch(name)?;
    if matches!(command, Branch::Create(_)) {
        // This only adds a ref. The index and working files stay as they are.
        repo.idle()?;
    } else {
        repo.clean(false)?;
    }
    let exists = repo.has_branch(name)?;
    let mut cmd = repo.command();
    let label = match &command {
        Branch::Create(_) => {
            if exists {
                return Err(Error::run("이미 존재하는 브랜치입니다."));
            }
            repo.bytes(&["rev-parse", "--verify", "HEAD^{commit}"])?;
            cmd.args(["branch", "--no-track", "--", name, "HEAD"]);
            "브랜치 생성"
        }
        Branch::Switch(_) | Branch::Delete(_) => {
            if !exists {
                return Err(Error::run("로컬 브랜치가 없습니다."));
            }
            unused(&repo, name)?;
            // On a detached HEAD, a branch merged into HEAD may hold the only ref to its commits.
            if !predicate(
                repo.command().args(["symbolic-ref", "--quiet", "HEAD"]),
                "HEAD 확인",
            )? {
                return Err(Error::run(
                    "[보호] detached HEAD의 커밋을 먼저 브랜치로 보존하세요.",
                ));
            }
            if matches!(command, Branch::Switch(_)) {
                cmd.args(["switch", "--no-guess", "--no-overwrite-ignore", "--", name]);
                "브랜치 전환"
            } else {
                let full = format!("refs/heads/{name}");
                let upstream = repo.line(&["for-each-ref", "--format=%(upstream)", "--", &full])?;
                for base in
                    std::iter::once("HEAD").chain(Some(upstream.as_str()).filter(|s| !s.is_empty()))
                {
                    if !predicate(
                        repo.command()
                            .args(["merge-base", "--is-ancestor", &full, base]),
                        "병합 여부 확인",
                    )? {
                        return Err(Error::run(format!(
                            "[보호] {base}에 미병합된 브랜치입니다."
                        )));
                    }
                }
                cmd.args(["branch", "-d", "--", name]);
                "로컬 브랜치 삭제"
            }
        }
        Branch::List { .. } => unreachable!(),
    };
    change(
        &mut cmd,
        &format!("{label}: {} / {name}", target.name),
        target.mode.apply,
    )
}
