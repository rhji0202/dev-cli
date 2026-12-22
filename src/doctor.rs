use crate::{
    Result,
    catalog::{Catalog, Kind},
    platform::{self, Editor},
    restore, safe_fs,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    Warn,
    Error,
}

#[derive(Serialize)]
struct Check {
    id: String,
    project: Option<String>,
    status: Status,
    message: String,
    hint: Option<String>,
}

#[derive(Default, Serialize)]
struct Summary {
    ok: usize,
    warn: usize,
    error: usize,
}

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    checks: Vec<Check>,
    summary: Summary,
    #[serde(skip_serializing_if = "Option::is_none")]
    actions: Option<Vec<restore::Action>>,
}

impl Report {
    fn new() -> Self {
        Self {
            schema_version: 1,
            checks: vec![],
            summary: Summary::default(),
            actions: None,
        }
    }
    fn add(
        &mut self,
        id: &str,
        project: Option<&str>,
        status: Status,
        message: String,
        hint: Option<&str>,
    ) {
        match status {
            Status::Ok => self.summary.ok += 1,
            Status::Warn => self.summary.warn += 1,
            Status::Error => self.summary.error += 1,
        }
        self.checks.push(Check {
            id: id.to_owned(),
            project: project.map(str::to_owned),
            status,
            message,
            hint: hint.map(str::to_owned),
        });
    }
    fn check(
        &mut self,
        id: &str,
        project: Option<&str>,
        result: std::result::Result<String, String>,
        hint: &str,
    ) {
        match result {
            Ok(message) => self.add(id, project, Status::Ok, message, None),
            Err(message) => self.add(id, project, Status::Error, message, Some(hint)),
        }
    }
    fn print(&self, json: bool) {
        if json {
            println!("{}", serde_json::to_string_pretty(self).unwrap());
            return;
        }
        for action in self.actions.iter().flatten() {
            action.print();
        }
        for check in &self.checks {
            let label = match check.status {
                Status::Ok => "OK",
                Status::Warn => "WARN",
                Status::Error => "ERROR",
            };
            let project = check.project.as_deref().unwrap_or("공통");
            println!("[{label}] {project} {}  {}", check.id, check.message);
            if let Some(hint) = &check.hint {
                println!("       {hint}");
            }
        }
        println!(
            "결과   정상 {}건 · 경고 {}건 · 오류 {}건",
            self.summary.ok, self.summary.warn, self.summary.error
        );
    }
}

fn tool_key(tool: &str) -> String {
    if cfg!(windows) {
        tool.to_lowercase().trim_end_matches(".exe").to_owned()
    } else {
        tool.to_owned()
    }
}

fn version_message(program: &Path, version: String) -> String {
    format!(
        "{}  {}",
        program.display(),
        version.lines().next().unwrap_or("")
    )
}

fn diagnose(catalog: &Catalog, filter: Option<&str>, report: &mut Report) {
    let restoring = report.actions.is_some();
    let check_local = |p: &Path| -> std::result::Result<(), String> {
        if restoring {
            safe_fs::local_path(p)
                .and_then(|()| safe_fs::inspect(p))
                .map(drop)
                .map_err(|e| e.message)
        } else {
            Ok(())
        }
    };
    let root_result = check_local(&catalog.root)
        .and_then(|()| fs::read_dir(&catalog.root).map_err(|e| e.to_string()));
    let root_ok = root_result.is_ok();
    report.check(
        "root",
        None,
        root_result
            .map(|_| catalog.root.display().to_string())
            .map_err(|e| format!("{}: {e}", catalog.root.display())),
        "local.toml의 root 경로와 권한을 확인하세요.",
    );
    let git = crate::remote::git().map_err(|e| e.message);
    let git_version = git.as_ref().map_err(Clone::clone).and_then(|p| {
        if restoring {
            Ok(p.display().to_string())
        } else {
            platform::tool_version(p).map(|v| version_message(p, v))
        }
    });
    report.check(
        "tool.git",
        None,
        git_version,
        "git --version 및 PATH를 확인하세요.",
    );

    let editor = Editor::find(&catalog.editor);
    let same_as_git = editor
        .as_ref()
        .ok()
        .is_some_and(|e| Some(&e.program) == git.as_ref().ok());
    if !same_as_git {
        let version = editor.as_ref().map_err(Clone::clone).and_then(|e| {
            if report.actions.is_some() {
                Ok(e.program.display().to_string())
            } else {
                e.version().map(|v| version_message(&e.program, v))
            }
        });
        report.check(
            "editor",
            None,
            version,
            "local.toml의 editor 및 편집기 설치 경로를 확인하세요.",
        );
    }

    let mut tools = BTreeSet::from([tool_key("git"), tool_key(&catalog.editor)]);
    let mut executables: BTreeSet<PathBuf> = git
        .iter()
        .cloned()
        .chain(editor.iter().map(|e| e.program.clone()))
        .collect();
    let mut git_results = BTreeMap::new();
    for (name, project) in &catalog.projects {
        if filter.is_some_and(|f| f != name) {
            continue;
        }
        let owner = Some(name.as_str());
        for tool in &project.tools {
            if !tools.insert(tool_key(tool)) {
                continue;
            }
            let version = match platform::find_tool(tool) {
                Ok(program) => {
                    if !executables.insert(program.clone()) {
                        continue;
                    }
                    Ok(program.display().to_string())
                }
                Err(e) => Err(e),
            };
            report.check(
                &format!("tool.{tool}"),
                owner,
                version,
                &format!("{tool} --version 및 PATH를 확인하세요."),
            );
        }
        if project.kind == Kind::Workspace
            && let Ok(editor) = &editor
        {
            report.check(
                "workspace.editor",
                owner,
                editor
                    .supports(project.kind)
                    .map(|()| "VS Code 작업 공간 지원".to_owned()),
                "local.toml에서 editor를 code로 지정하세요.",
            );
        }
        let path = catalog.path(name);
        if !root_ok && path.starts_with(&catalog.root) {
            continue;
        }
        let result = check_local(path).and_then(|()| project.kind.check(path));
        let accessible = result.is_ok();
        if accessible && project.kind == Kind::Workspace {
            report.check(
                "workspace.file",
                owner,
                crate::scan::validate(path, &mut None)
                    .map(|_| "작업 공간 형식 확인".into())
                    .map_err(|_| "작업 공간 파일 형식 또는 folders가 잘못되었습니다.".into()),
                "소속 저장소에서 .code-workspace 파일을 복원하고 folders를 확인하세요.",
            );
        }
        report.check(
            "path",
            owner,
            result.map(|()| path.display().to_string()),
            "projects.toml의 path 또는 local.toml의 paths를 확인하세요.",
        );
        if accessible
            && project.kind == Kind::Repo
            && let Ok(git) = &git
        {
            let result = fs::canonicalize(path)
                .map_err(|e| format!("{}: {e}", path.display()))
                .and_then(|actual| {
                    git_results
                        .entry(actual.clone())
                        .or_insert_with(|| {
                            if restoring {
                                crate::remote::repo_config(path)
                                    .map_err(|e| e.message)?
                                    .map(|_| path.display().to_string())
                                    .ok_or_else(|| "저장소의 Git 메타데이터를 확인하세요.".into())
                            } else {
                                crate::git::root(git, &actual)
                            }
                        })
                        .clone()
                });
            report.check(
                "git.root",
                owner,
                result,
                "해당 경로에서 git rev-parse --show-toplevel을 확인하세요.",
            );
        }
        if let Some(legacy) = catalog.legacy.get(name) {
            let actual =
                check_local(path).and_then(|()| fs::canonicalize(path).map_err(|e| e.to_string()));
            for old in legacy {
                let dest = (|| {
                    if restoring {
                        safe_fs::local_path(old).map_err(|e| e.message)?;
                        let parent = old
                            .parent()
                            .ok_or_else(|| "상위 경로가 없습니다.".to_owned())?;
                        check_local(parent)?;
                        if let Ok(link) = fs::read_link(old) {
                            check_local(&parent.join(link))?;
                        } else {
                            check_local(old)?;
                        }
                    }
                    fs::canonicalize(old).map_err(|e| e.to_string())
                })();
                let message = match (dest, &actual) {
                    (Ok(dest), Ok(actual)) if &dest == actual => {
                        report.add(
                            "legacy",
                            owner,
                            Status::Ok,
                            format!("{} → {}", old.display(), path.display()),
                            None,
                        );
                        continue;
                    }
                    (Ok(dest), _) => format!(
                        "이전 경로 {} → {}, 예상 대상 {}",
                        old.display(),
                        dest.display(),
                        path.display()
                    ),
                    (Err(e), _) => format!("이전 경로 {} 연결 확인 실패: {e}", old.display()),
                };
                report.add(
                    "legacy",
                    owner,
                    Status::Warn,
                    message,
                    Some(&format!("local.toml의 legacy_paths.{name}를 확인하세요.")),
                );
            }
        }
    }
}

pub fn restore_report(
    catalog: &Catalog,
    name: Option<&str>,
    mirror: Option<&Path>,
    apply: bool,
    json: bool,
) -> Result<u8> {
    let mut report = Report::new();
    report.add(
        "config",
        None,
        Status::Ok,
        "설정을 검증했습니다.".into(),
        None,
    );
    fix(catalog, name, mirror, apply, &mut report)?;
    report.print(json);
    Ok(u8::from(report.summary.error != 0))
}

fn fix(
    catalog: &Catalog,
    name: Option<&str>,
    mirror: Option<&Path>,
    apply: bool,
    report: &mut Report,
) -> Result<()> {
    let actions = restore::actions(catalog, name, mirror, apply, true)?;
    for action in &actions {
        if action.status == "failed" {
            report.add(
                "fix",
                action.project.as_deref(),
                Status::Error,
                action.message.clone(),
                Some("기존 경로, 접근 권한 및 복제 원본을 확인한 뒤 다시 실행하세요."),
            );
        }
    }
    report.actions = Some(actions);
    diagnose(catalog, name, report);
    Ok(())
}

pub fn run(
    name: Option<&str>,
    json: bool,
    repair: bool,
    apply: bool,
    mirror: Option<&Path>,
) -> Result<u8> {
    let mut report = Report::new();
    let result: Result<()> = (|| {
        if repair {
            safe_fs::config(&crate::catalog::config_dir()?)?;
        }
        let catalog = Catalog::load()?;
        let filter = name
            .map(|s| catalog.lookup(s).map(|(key, _)| key))
            .transpose()?;
        report.add(
            "config",
            None,
            Status::Ok,
            "설정을 읽었습니다.".into(),
            None,
        );
        if repair {
            let remotes = restore::remotes(&catalog, filter, apply)?;
            fix(&catalog, filter, mirror, apply, &mut report)?;
            report.actions.get_or_insert_default().extend(remotes);
        } else {
            diagnose(&catalog, filter, &mut report);
        }
        Ok(())
    })();
    let code = match result {
        Ok(()) => u8::from(report.summary.error != 0),
        Err(e) => {
            report.add(
                "config",
                None,
                Status::Error,
                e.message,
                Some("dev init 및 두 TOML 파일의 이름과 값을 확인하세요."),
            );
            e.code
        }
    };
    report.print(json);
    Ok(code)
}
