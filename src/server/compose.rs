// Docker runs compose services detached, outside any supervised process tree,
// so their lifecycle and status go through the docker compose CLI instead.
use super::{Plan, ServerRow};
use crate::{Error, Result, environment::Variables, safe_fs::error};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::{Command, Stdio},
};

fn compose(plan: &Plan, env: &Variables) -> Command {
    let mut cmd = Command::new(&plan.program);
    cmd.current_dir(&plan.cwd)
        .envs(env)
        .stdin(Stdio::null())
        .arg("compose");
    cmd
}

fn service(plan: &Plan) -> &str {
    plan.compose.as_deref().expect("compose plan")
}

fn run(name: &str, mut cmd: Command) -> Result<()> {
    let status = cmd.status().map_err(error)?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::run(format!(
            "{name}: docker compose 실패 ({status})"
        )))
    }
}

pub(super) fn up(name: &str, plan: &Plan, env: &Variables) -> Result<()> {
    let mut cmd = compose(plan, env);
    cmd.args(["up", "-d", "--wait", "--wait-timeout"])
        .arg(plan.startup.to_string())
        .arg(service(plan));
    run(name, cmd)?;
    println!("{name}: running");
    Ok(())
}

pub(super) fn down(name: &str, plan: &Plan, env: &Variables) -> Result<()> {
    let mut cmd = compose(plan, env);
    cmd.args(["stop", service(plan)]);
    run(name, cmd)?;
    println!("{name}: stopped");
    Ok(())
}

pub(super) fn logs(
    name: &str,
    plan: &Plan,
    env: &Variables,
    tail: usize,
    follow: bool,
) -> Result<()> {
    let mut cmd = compose(plan, env);
    cmd.args(["logs", "--tail"]).arg(tail.to_string());
    if follow {
        cmd.arg("--follow");
    }
    cmd.arg(service(plan));
    run(name, cmd)
}

// `docker compose ps --format json` prints one object per line, or one array in older releases.
fn list(plan: &Plan) -> std::result::Result<Vec<Value>, String> {
    let out = compose(plan, &Variables::default())
        .args(["ps", "--all", "--format", "json"])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("docker compose ps 실패")
            .trim()
            .to_owned());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.trim();
    if text.starts_with('[') {
        serde_json::from_str(text).map_err(|e| e.to_string())
    } else {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
            .collect()
    }
}

fn row(items: &[Value], service: &str) -> ServerRow {
    let Some(item) = items.iter().find(|i| i["Service"] == service) else {
        return ServerRow::default();
    };
    let state = item["State"].as_str().unwrap_or_default();
    let health = item["Health"].as_str().unwrap_or_default();
    let phase = match (state, health) {
        ("running", "starting") | ("restarting", _) => "starting",
        ("running", _) => "running",
        _ => "stopped",
    };
    let ports: BTreeSet<u64> = item["Publishers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["PublishedPort"].as_u64())
        .filter(|p| *p > 0)
        .collect();
    ServerRow {
        phase,
        ports: if ports.is_empty() {
            "-".into()
        } else {
            ports
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        },
        detail: match (state, health) {
            (_, "unhealthy") => "unhealthy".into(),
            ("running" | "restarting" | "exited" | "created", _) => String::new(),
            (other, _) => other.to_owned(),
        },
        ..ServerRow::default()
    }
}

/// Status rows for compose servers, with one `docker compose ps` per project folder.
pub(super) fn status(servers: Vec<(String, Result<Plan>)>) -> BTreeMap<String, ServerRow> {
    let mut listed = BTreeMap::<PathBuf, std::result::Result<Vec<Value>, String>>::new();
    servers
        .into_iter()
        .map(|(name, plan)| {
            let row = match plan {
                Ok(plan) => match listed
                    .entry(plan.cwd.clone())
                    .or_insert_with(|| list(&plan))
                {
                    Ok(items) => row(items, service(&plan)),
                    Err(e) => unknown(e.clone()),
                },
                Err(e) => unknown(e.message),
            };
            (name, row)
        })
        .collect()
}

fn unknown(detail: String) -> ServerRow {
    ServerRow {
        phase: "unknown",
        detail,
        ..ServerRow::default()
    }
}
