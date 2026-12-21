use super::{Action, Plan, Target, check_port, control, overview, plan, private_dir, start};
use crate::{
    Error, Result,
    catalog::{self, Catalog},
    cli::{Members, Workspace},
    environment, storage,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const FILE: &str = "workspaces.toml";
type Groups = BTreeMap<String, Vec<String>>;

fn lookup<'a>(groups: &'a Groups, name: &str) -> Result<&'a str> {
    let folded = name.to_lowercase();
    groups
        .keys()
        .find(|key| key.to_lowercase() == folded)
        .map(String::as_str)
        .ok_or_else(|| Error::config(format!("등록되지 않은 그룹: {name}")))
}

pub fn run(command: Workspace) -> Result<()> {
    let dir = catalog::config_dir()?;
    let write = match &command {
        Workspace::Create(m) | Workspace::Edit(m) => !m.dry_run,
        Workspace::Remove(t) | Workspace::Up(t) | Workspace::Down(t) | Workspace::Restart(t) => {
            !t.dry_run
        }
        _ => false,
    };
    let (catalog, _lock) = storage::device_catalog(&dir, write)?;
    let text = storage::device_text(&dir, FILE)?.unwrap_or_default();
    let mut groups: Groups = toml::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::config("workspaces.toml 형식을 확인하세요."))?;
    let mut names = BTreeSet::new();
    for (key, members) in &groups {
        let mut unique = BTreeSet::new();
        if !catalog::valid_name(key)
            || !names.insert(key.to_lowercase())
            || members.is_empty()
            || members
                .iter()
                .any(|m| !catalog::valid_name(m) || !unique.insert(m.to_lowercase()))
        {
            return Err(Error::config(
                "workspaces.toml의 그룹 이름과 멤버 중복을 확인하세요.",
            ));
        }
    }
    let runtime = dir.join("runtime");
    let create = matches!(&command, Workspace::Create(_));
    match command {
        Workspace::List => {
            println!("그룹\t프로젝트");
            for (k, v) in groups {
                println!("{k}\t{}", v.join(", "));
            }
            return Ok(());
        }
        Workspace::Show { name } => {
            let k = lookup(&groups, &name)?;
            println!("{k}: {}", groups[k].join(", "));
            return Ok(());
        }
        Workspace::Status { name } => {
            let k = lookup(&groups, &name)?;
            let rows = overview(&catalog, false)?;
            println!("프로젝트\t상태\tTCP\t소유 그룹");
            for member in &groups[k] {
                let row = rows.get(member).cloned().unwrap_or_default();
                println!(
                    "{member}\t{}\t{}\t{}",
                    row.phase,
                    row.ports,
                    row.workspace.as_deref().unwrap_or("-")
                );
            }
            return Ok(());
        }
        Workspace::Create(Members { name, projects, .. })
        | Workspace::Edit(Members { name, projects, .. }) => {
            if !catalog::valid_name(&name) {
                return Err(Error::config("그룹 이름을 확인하세요."));
            }
            let name = if create {
                if lookup(&groups, &name).is_ok() {
                    return Err(Error::config("이미 등록된 그룹입니다."));
                }
                name
            } else {
                lookup(&groups, &name)?.to_owned()
            };
            let mut members = Vec::new();
            let compose = plan::compose_servers(&dir)?;
            for project in projects {
                let key = plan::find(&catalog, &dir, &project)?;
                if compose.contains(&key) {
                    return Err(compose_member(&key));
                }
                if members.contains(&key) {
                    return Err(Error::config(format!("중복 프로젝트: {key}")));
                }
                members.push(key);
            }
            if let Some(previous) = groups.get(&name) {
                allow_removal(
                    &runtime,
                    &name,
                    previous.iter().filter(|m| !members.contains(m)),
                )?;
            }
            println!(
                "{}{name}: {}",
                if write { "" } else { "[dry-run] " },
                members.join(", ")
            );
            groups.insert(name, members);
        }
        Workspace::Remove(t) => {
            let k = lookup(&groups, &t.name)?.to_owned();
            allow_removal(&runtime, &k, groups[&k].iter())?;
            groups.remove(&k);
            println!("{}{k}: 그룹 삭제", if write { "" } else { "[dry-run] " });
        }
        action => {
            let (t, action) = match action {
                Workspace::Up(t) => (t, Action::Up),
                Workspace::Down(t) => (t, Action::Down),
                Workspace::Restart(t) => (t, Action::Restart),
                _ => unreachable!(),
            };
            let k = lookup(&groups, &t.name)?;
            let _control = control(&runtime, t.dry_run)?;
            return manage(&dir, &catalog, k, &groups[k], action, t.dry_run);
        }
    }
    if write {
        storage::save_device(
            &dir,
            FILE,
            &toml::to_string(&groups).map_err(|_| Error::run("그룹 저장 형식 오류"))?,
        )?;
    }
    Ok(())
}

// Group ownership is recorded by supervisors, which compose services do not have.
fn compose_member(name: &str) -> Error {
    Error::config(format!(
        "{name}: compose 서비스는 그룹에 넣을 수 없습니다. dev up <프로젝트>로 함께 시작하세요."
    ))
}

fn owned(target: &Target, workspace: &str) -> Result<bool> {
    Ok(target
        .state()?
        .is_some_and(|s| s.workspace.as_deref() == Some(workspace)))
}

fn allow_removal<'a>(
    runtime: &Path,
    group: &str,
    removed: impl Iterator<Item = &'a String>,
) -> Result<()> {
    for name in removed {
        let target = Target::new(runtime, name);
        if target.held()? && owned(&target, group)? {
            return Err(Error::run(format!(
                "{name}: 먼저 dev workspace down 또는 dev down으로 종료하세요."
            )));
        }
    }
    Ok(())
}

struct Pending {
    name: String,
    target: Target,
    active: bool,
    plan: Plan,
    env: environment::Variables,
}

// Caller holds the global runtime lock from preflight through rollback.
fn manage(
    dir: &Path,
    catalog: &Catalog,
    group: &str,
    members: &[String],
    action: Action,
    dry: bool,
) -> Result<()> {
    let runtime = dir.join("runtime");
    if dry {
        println!("[dry-run] {group}");
    }
    if action == Action::Down {
        let mut failures = Vec::new();
        for name in members.iter().rev() {
            let target = Target::new(&runtime, name);
            let result = (|| {
                if !target.held()? {
                    target.check_orphan()?;
                    println!("{name}: stopped");
                } else if owned(&target, group)? {
                    println!("{name}: down");
                    if !dry {
                        target.stop()?;
                    }
                } else {
                    println!("{name}: 기존 서버 유지");
                }
                Ok(())
            })();
            if let Err(Error { message, .. }) = result {
                failures.push(format!("{name}: {message}"));
            }
        }
        return if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::run(failures.join("\n")))
        };
    }

    let mut pending = Vec::new();
    let mut ports = BTreeSet::new();
    for name in members {
        let target = Target::new(&runtime, name);
        let active = target.held()?;
        if active && (action == Action::Up || !owned(&target, group)?) {
            println!("{name}: 기존 서버 유지");
            continue;
        }
        if !active {
            target.check_orphan()?;
        }
        if plan::find(catalog, dir, name).ok().as_ref() != Some(name) {
            return Err(Error::config(format!(
                "그룹 멤버가 등록 해제되었습니다: {name}"
            )));
        }
        let plan = plan::resolve(catalog, name, dir)?;
        if plan.compose.is_some() {
            return Err(compose_member(name));
        }
        if let Some(port) = plan.port
            && !ports.insert(port)
        {
            return Err(Error::config(format!("그룹 내 TCP 포트 중복: {port}")));
        }
        check_port(&plan, &target, active)?;
        let env = environment::variables(dir, name)?;
        println!(
            "{name}: {} {} (예상 TCP {})",
            if active { "restart" } else { "up" },
            plan.program.display(),
            plan.port.map_or_else(|| "-".into(), |p| p.to_string())
        );
        pending.push(Pending {
            name: name.clone(),
            target,
            active,
            plan,
            env,
        });
    }
    if dry {
        return Ok(());
    }
    let mut started: Vec<Target> = Vec::new();
    for Pending {
        name,
        target,
        active,
        plan,
        env,
    } in pending
    {
        let result = (|| {
            // A listener outside dev may have appeared since the batch was planned.
            check_port(&plan, &target, active)?;
            private_dir(&target.dir)?;
            if active {
                target.stop()?;
            }
            start(&target, name.clone(), plan, env, Some(group.to_owned()))
        })();
        if let Err(e) = result {
            let mut failures = vec![format!("{name}: {}", e.message)];
            for new in started.iter().rev() {
                if let Err(e) = new.stop() {
                    failures.push(format!("롤백 실패: {}", e.message));
                }
            }
            return Err(Error::run(failures.join("\n")));
        }
        if !active {
            started.push(target);
        }
    }
    Ok(())
}
