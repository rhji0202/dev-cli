pub mod github;
pub mod orca;

use crate::{catalog::Catalog, platform};
use serde_json::{Value, json};
use std::{process::Command, time::Duration};

pub struct Report {
    code: u8,
    status: &'static str,
    message: String,
    data: Value,
}

type Result<T> = std::result::Result<T, Report>;

pub fn usage_error() -> Report {
    Report::new(
        2,
        "invalid_arguments",
        "명령 인자를 확인하세요. dev github --help 또는 dev orca --help에서 사용법을 볼 수 있습니다. PR 번호는 양의 정수입니다.",
    )
}

impl Report {
    fn new(code: u8, status: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            status,
            message: message.into(),
            data: Value::Null,
        }
    }
    fn with(mut self, data: Value) -> Self {
        self.data = data;
        self
    }
    fn invalid() -> Self {
        Self::new(
            1,
            "invalid_response",
            "외부 CLI의 응답 형식을 확인하세요. CLI 버전이 호환되지 않을 수 있습니다.",
        )
    }
    pub fn print(mut self, as_json: bool) -> u8 {
        // Free-form PR titles, branch names and display names may contain secrets.
        redact(&mut self.data);
        if as_json {
            println!(
                "{}",
                json!({"schema_version":1,"status":self.status,"message":self.message,"data":self.data})
            );
        } else {
            println!("{}", self.message);
            if !self.data.is_null() {
                display(&self.data, 0);
            }
        }
        self.code
    }
}

fn redact(data: &mut Value) {
    match data {
        Value::Object(map) => map.values_mut().for_each(redact),
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::String(s) => {
            let lower = s.to_ascii_lowercase();
            if [
                "://",
                "ghp_",
                "gho_",
                "ghu_",
                "ghs_",
                "ghr_",
                "github_pat_",
                "bearer ",
            ]
            .iter()
            .any(|p| lower.contains(p))
                || ["GH_TOKEN", "GITHUB_TOKEN", "ORCA_PAIRING_CODE"]
                    .iter()
                    .filter_map(|k| std::env::var(k).ok())
                    .any(|v| !v.is_empty() && s.contains(&v))
            {
                *s = "[숨김]".into();
            } else {
                s.retain(|c| !c.is_control());
            }
        }
        _ => {}
    }
}

fn display(value: &Value, indent: usize) {
    match value {
        Value::Array(items) => {
            for item in items {
                display(item, indent);
            }
        }
        Value::Object(fields) => {
            let mut line = Vec::new();
            for (key, value) in fields {
                if !value.is_object() && !value.is_array() && !value.is_null() {
                    line.push(format!(
                        "{key}={}",
                        value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string())
                    ));
                }
            }
            if !line.is_empty() {
                println!("{:indent$}{}", "", line.join("  "));
            }
            for (key, child) in fields {
                if child.is_object() || child.is_array() {
                    println!("{:indent$}{key}", "");
                    display(child, indent + 2);
                }
            }
        }
        _ => println!("{value}"),
    }
}

fn catalog() -> Result<Catalog> {
    Catalog::load().map_err(|_| {
        Report::new(
            2,
            "invalid_config",
            "프로젝트 설정을 읽을 수 없습니다. dev list로 확인하세요.",
        )
    })
}

fn project<'a>(catalog: &'a Catalog, key: &str) -> Result<(&'a str, &'a crate::catalog::Project)> {
    let name = catalog.owner(key).ok_or_else(|| {
        Report::new(
            2,
            "unknown_project",
            "등록된 프로젝트 이름 또는 별칭을 지정하세요. dev list로 확인할 수 있습니다.",
        )
    })?;
    Ok((name, &catalog.projects[name]))
}

fn call(tool: &'static str, args: &[&str]) -> Result<platform::Captured> {
    let path = platform::find_tool(tool).map_err(|_| {
        Report::new(
            1,
            "cli_missing",
            format!("{tool} 실행 파일을 PATH에서 찾을 수 없습니다."),
        )
    })?;
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(Report::new(
            1,
            "cli_missing",
            format!("PATH에 {tool}.exe가 필요합니다."),
        ));
    }
    let mut cmd = Command::new(&path);
    cmd.args(args)
        .current_dir(path.parent().expect("absolute tool path"))
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
        .env("GH_HOST", "github.com")
        .env("GH_PAGER", "")
        .env("NO_COLOR", "1")
        .env("LC_ALL", "C")
        .env_remove("GH_REPO")
        .env_remove("GH_DEBUG")
        .env_remove("DEBUG")
        .env_remove("ORCA_ENVIRONMENT")
        .env_remove("ORCA_PAIRING_CODE");
    const LIMIT: usize = 8 * 1024 * 1024;
    let out = platform::capture_streams(&mut cmd, Duration::from_secs(10), LIMIT + 1, 16384)
        .map_err(|err| {
            if err.contains("제한 시간") {
                Report::new(
                    1,
                    "timeout",
                    format!("{tool} 응답이 제한 시간 10초를 넘겼습니다."),
                )
            } else {
                Report::new(1, "cli_error", format!("{tool} 실행에 실패했습니다."))
            }
        })?;
    if out.stdout.len() > LIMIT {
        return Err(Report::new(
            1,
            "output_limit",
            "외부 CLI 응답이 8 MiB를 넘었습니다.",
        ));
    }
    Ok(out)
}
