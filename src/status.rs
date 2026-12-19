use crate::{
    Result,
    catalog::{Catalog, Kind},
    git, platform,
};
use std::{fs, path::Path};

#[derive(Default)]
pub(crate) struct Summary<'a> {
    pub branch: &'a [u8],
    pub oid: &'a [u8],
    pub upstream: Option<&'a [u8]>,
    pub divergence: Option<&'a [u8]>,
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
    pub ignored: usize,
}

pub(crate) fn parse(bytes: &[u8]) -> std::result::Result<Summary<'_>, String> {
    let mut status = Summary::default();
    let mut records = bytes.split(|&b| b == 0);
    while let Some(record) = records.next() {
        if let Some(branch) = record.strip_prefix(b"# branch.head ") {
            status.branch = branch;
        } else if let Some(oid) = record.strip_prefix(b"# branch.oid ") {
            status.oid = oid;
        } else if let Some(upstream) = record.strip_prefix(b"# branch.upstream ") {
            status.upstream = Some(upstream);
        } else if let Some(ab) = record.strip_prefix(b"# branch.ab ") {
            status.divergence = Some(ab);
        } else if record.starts_with(b"? ") {
            status.untracked += 1;
        } else if record.starts_with(b"! ") {
            status.ignored += 1;
        } else if matches!(record.first(), Some(b'1' | b'2' | b'u')) {
            let xy = record.get(2..4).ok_or("Git 상태 레코드 오류")?;
            status.staged += usize::from(xy[0] != b'.');
            status.unstaged += usize::from(xy[1] != b'.');
            if record[0] == b'2' {
                records.next().ok_or("Git 이름 변경 레코드 오류")?;
            }
        }
    }
    if status.branch.is_empty() || status.oid.is_empty() {
        return Err("Git 브랜치 정보를 읽지 못했습니다.".into());
    }
    Ok(status)
}

pub(crate) fn describe(status: &Summary<'_>) -> std::result::Result<String, String> {
    let branch = if status.branch == b"(detached)" {
        format!(
            "detached HEAD @ {}",
            String::from_utf8_lossy(&status.oid[..8.min(status.oid.len())])
        )
    } else {
        String::from_utf8_lossy(status.branch).into_owned()
    };
    let initial = if status.oid == b"(initial)" {
        " (최초 커밋 전)"
    } else {
        ""
    };
    let tracking = match (status.upstream, status.divergence) {
        (Some(up), Some(ab)) => {
            let ab = String::from_utf8_lossy(ab);
            let (ahead, behind) = ab.split_once(' ').ok_or("Git ahead/behind 형식 오류")?;
            format!(
                "{} ahead {} behind {}",
                String::from_utf8_lossy(up),
                ahead.trim_start_matches('+'),
                behind.trim_start_matches('-')
            )
        }
        (Some(up), None) => format!("{} (ahead/behind 확인 불가)", String::from_utf8_lossy(up)),
        _ => "upstream 없음".to_owned(),
    };
    Ok(format!(
        "{branch}{initial}   staged {}   unstaged {}   untracked {}   {tracking}",
        status.staged, status.unstaged, status.untracked
    ))
}

pub(crate) fn records(
    git: &Path,
    path: &Path,
    ignored: bool,
) -> std::result::Result<Vec<u8>, String> {
    read_records(filtered_command(git, path)?, path, ignored)
}

fn filtered_command(git: &Path, path: &Path) -> std::result::Result<std::process::Command, String> {
    let mut cmd = git::command(git, path);
    // A repository's clean/process filter is an external program. A status
    // probe must not launch it just to compare a file whose stat data changed.
    let (code, keys) = platform::capture_status(
        git::command(git, path).args([
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|process|required)$",
        ]),
        std::time::Duration::from_secs(10),
        usize::MAX,
    )?;
    if !matches!(code.code(), Some(0 | 1)) {
        return Err(format!("Git 필터 설정 확인 실패 ({code})"));
    }
    for key in std::str::from_utf8(&keys)
        .map_err(|_| "Git 필터 이름에 UTF-8이 필요합니다.")?
        .split('\0')
        .filter(|s| !s.is_empty())
    {
        let value = if key.ends_with(".required") {
            "false"
        } else {
            ""
        };
        cmd.arg("-c").arg(format!("{key}={value}"));
    }
    Ok(cmd)
}

fn read_records(
    mut cmd: std::process::Command,
    path: &Path,
    ignored: bool,
) -> std::result::Result<Vec<u8>, String> {
    cmd.args([
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--ahead-behind",
        "--untracked-files=all",
        "--ignore-submodules=none",
        "--renames",
    ]);
    if ignored {
        cmd.arg("--ignored=matching");
    }
    platform::capture(&mut cmd, std::time::Duration::from_secs(60), usize::MAX)
        .map_err(|e| format!("{}: git status 실패 ({e})", path.display()))
}

pub(crate) fn inspect(git: &Path, path: &Path) -> std::result::Result<String, String> {
    let actual = fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let cmd = std::thread::scope(|scope| {
        let root = scope.spawn(|| git::root(git, &actual));
        let cmd = filtered_command(git, &actual);
        root.join().expect("Git root worker")?;
        cmd
    })?;
    describe(&parse(&read_records(cmd, &actual, false)?)?)
}

pub fn run(catalog: &Catalog, name: Option<&str>) -> Result<u8> {
    let filter = name
        .map(|n| catalog.lookup(n).map(|(key, _)| key))
        .transpose()?;
    let entries: Vec<_> = catalog
        .projects
        .iter()
        .filter(|(key, _)| filter.is_none_or(|name| name == key.as_str()))
        .collect();
    let git = entries
        .iter()
        .any(|(_, p)| p.kind == Kind::Repo)
        .then(|| platform::find_tool("git"));
    let inspect_one = |(key, project): &(&String, &crate::catalog::Project)| {
        let path = catalog.path(key);
        project.kind.check(path).and_then(|()| match project.kind {
            Kind::Workspace => Ok(format!("workspace   {}", path.display())),
            Kind::Repo => match git.as_ref().expect("repository selected") {
                Ok(program) => inspect(program, path),
                Err(error) => Err(error.clone()),
            },
        })
    };
    let mut failed = false;
    // Bounded fan-out keeps the number of Git processes independent of catalog size.
    for batch in entries.chunks(4) {
        let results = if batch.len() == 1 {
            vec![inspect_one(&batch[0])]
        } else {
            std::thread::scope(|scope| {
                batch
                    .iter()
                    .map(|entry| scope.spawn(|| inspect_one(entry)))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|task| task.join().expect("status worker"))
                    .collect()
            })
        };
        for ((key, _), result) in batch.iter().zip(results) {
            match result {
                Ok(summary) => println!("{key}\t{summary}"),
                Err(error) => {
                    println!("{key}\t[오류] {error}");
                    failed = true;
                }
            }
        }
    }
    if catalog.projects.is_empty() {
        println!("등록된 대상이 없습니다.");
    }
    Ok(u8::from(failed))
}
