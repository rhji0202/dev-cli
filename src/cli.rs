use crate::{Error, Result, catalog::Catalog};
use clap::{Parser, Subcommand};
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    name = "dev",
    bin_name = "dev",
    version,
    about = "개발 저장소와 작업 공간 관리"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(clap::Args)]
pub struct Mode {
    /// 계획을 실제 적용합니다
    #[arg(long, conflicts_with = "dry_run")]
    pub apply: bool,
    /// 변경 없이 계획만 표시합니다 (기본값)
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(clap::Args)]
pub struct RestoreOptions {
    #[command(flatten)]
    pub mode: Mode,
    /// HTTPS 대신 지정한 로컬 미러에서 복제합니다
    #[arg(long, value_name = "DIR")]
    pub mirror_dir: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum Backup {
    /// 설정 스냅샷 저장을 미리 보거나 적용합니다
    Create {
        /// 제한된 npm 계열 실행 설정도 포함합니다
        #[arg(long)]
        include_servers: bool,
        #[command(flatten)]
        mode: Mode,
    },
    /// 로컬 스냅샷을 나열합니다
    List,
    /// 내용과 설정 형식을 확인합니다
    Verify {
        /// backup list에 표시된 스냅샷 ID
        id: String,
    },
    /// 누락된 설정 파일을 복원합니다
    Restore {
        /// backup list에 표시된 스냅샷 ID
        id: String,
        #[command(flatten)]
        mode: Mode,
    },
}

#[derive(Subcommand)]
pub enum Commands {
    /// 서명된 정식 릴리스를 확인합니다 (설치판은 적용·복구·자동 설정 지원)
    Update {
        #[command(subcommand)]
        action: Option<dev_cli::update::Action>,
    },
    /// 중단된 저장을 마무리하거나 검증된 백업에서 손상된 카탈로그를 복구합니다
    Recover {
        /// 복구에 사용할 스냅샷 ID (생략하면 중단된 저장만 마무리합니다)
        #[arg(long)]
        backup: Option<String>,
        #[command(flatten)]
        mode: Mode,
    },
    /// GitHub 저장소, PR, 검사와 이슈를 조회합니다
    #[command(visible_alias = "gh")]
    Github {
        #[command(subcommand)]
        command: Github,
        /// 결과와 오류를 JSON으로 출력합니다
        #[arg(long, global = true)]
        json: bool,
    },
    /// 로컬 Orca의 등록과 작업 공간을 확인합니다
    Orca {
        #[command(subcommand)]
        command: Orca,
        /// 결과와 오류를 JSON으로 출력합니다
        #[arg(long, global = true)]
        json: bool,
    },
    /// 프로젝트별 논리적 파일 크기를 집계합니다
    Disk {
        /// 프로젝트 이름 또는 별칭 (생략하면 전체)
        name: Option<String>,
        /// 결과를 JSON으로 출력합니다
        #[arg(long)]
        json: bool,
    },
    /// 확인된 산출물을 복구 폴더로 이동합니다
    Clean {
        /// 프로젝트 이름 또는 별칭 (생략하면 전체)
        #[arg(conflicts_with = "all")]
        name: Option<String>,
        /// 등록한 모든 프로젝트를 정리합니다 (--apply에서 이름을 생략할 때 필요)
        #[arg(long)]
        all: bool,
        /// 원본을 확인할 수 있는 의존성 복사본도 포함합니다
        #[arg(long)]
        dependencies: bool,
        #[command(flatten)]
        mode: Mode,
    },
    /// 로컬 설정 스냅샷을 관리합니다
    Backup {
        #[command(subcommand)]
        command: Backup,
    },
    /// 등록한 저장소의 상태를 보거나 추적 브랜치와 동기화합니다
    Git {
        #[command(subcommand)]
        command: Git,
    },
    /// 로컬 브랜치를 관리합니다
    Branch {
        #[command(subcommand)]
        command: Branch,
    },
    /// 연결 워크트리를 관리합니다
    Worktree {
        #[command(subcommand)]
        command: Worktree,
    },
    /// Git, 서버, TCP 포트와 설정 상태를 함께 봅니다
    Dashboard {
        /// 한 번만 출력하고 끝냅니다
        #[arg(long)]
        once: bool,
    },
    /// 프로젝트 또는 이름 있는 서버의 실행 설정을 확인하거나 변경합니다
    Config {
        /// 프로젝트 이름·별칭 또는 추가 서버 이름
        name: String,
        #[command(subcommand)]
        command: Option<Config>,
    },
    /// 프로젝트별 장치 환경 변수를 관리합니다
    Env {
        #[command(subcommand)]
        command: Env,
    },
    /// 장치의 프로젝트 그룹과 그룹별 서버를 관리합니다
    Workspace {
        #[command(subcommand)]
        command: Workspace,
    },
    /// 현재 CLI의 셸 자동완성 스크립트를 출력합니다
    Completion {
        /// 스크립트를 만들 셸
        shell: Shell,
    },
    /// 프로젝트 개발 서버를 백그라운드로 시작합니다
    Up(ServerTarget),
    /// 직접 시작한 서버 트리를 종료합니다
    Down(ServerTarget),
    /// 실행 구성을 확인하고 서버를 재시작합니다
    Restart(ServerTarget),
    /// 프로젝트별 서버 상태와 TCP 리스너를 확인합니다
    Ps,
    /// 개발 서버의 표준 출력과 오류를 확인합니다
    Logs {
        /// 프로젝트 이름·별칭 또는 추가 서버 이름 (생략하면 현재 폴더의 프로젝트)
        name: Option<String>,
        /// 마지막에서부터 표시할 줄 수
        #[arg(long, default_value_t = 50)]
        tail: usize,
        /// 서버가 종료될 때까지 새 출력을 이어서 표시합니다
        #[arg(long, short)]
        follow: bool,
    },
    /// 로컬 TCP 리스너와 소유 프로세스를 확인합니다
    Ports,
    #[command(hide = true, name = "__supervise")]
    Supervise,
    /// 이 장치의 개발 루트와 편집기를 설정합니다
    Init {
        /// 저장소를 모아 둔 기존 폴더 (기존 설정이 있으면 바꾸지 않습니다)
        #[arg(long, value_name = "PATH")]
        root: Option<PathBuf>,
        /// 편집기 프로그램 이름 또는 실행 파일의 절대 경로 (기존 설정이 있으면 바꾸지 않습니다)
        #[arg(long, value_name = "PROGRAM")]
        editor: Option<String>,
        /// 변경하지 않고 결과만 확인합니다
        #[arg(long)]
        dry_run: bool,
    },
    /// 등록된 대상과 경로의 존재 여부를 표시합니다
    List,
    /// 개발 루트에서 Git 저장소와 VS Code 작업 공간을 찾습니다
    Scan,
    /// 전체 또는 지정한 저장소의 로컬 Git 상태를 표시합니다
    Status {
        /// 프로젝트 이름 또는 별칭 (생략하면 전체)
        name: Option<String>,
    },
    /// Git 저장소나 .code-workspace 파일을 등록합니다
    Add {
        /// Git 저장소의 최상위 폴더 또는 .code-workspace 파일
        path: PathBuf,
        /// 등록할 이름 (기본값은 폴더 또는 파일 이름)
        #[arg(long)]
        name: Option<String>,
        /// 함께 쓸 별칭 (여러 번 지정할 수 있습니다)
        #[arg(long = "alias")]
        aliases: Vec<String>,
        /// 변경하지 않고 결과만 확인합니다
        #[arg(long)]
        dry_run: bool,
    },
    /// 목록에서 대상을 해제하고 장치의 서버 설정과 환경 변수를 삭제합니다 (프로젝트 파일 보존)
    Remove {
        /// 프로젝트 이름 또는 별칭
        name: String,
        /// 해제하지 않고 함께 삭제할 항목의 이름을 확인합니다
        #[arg(long)]
        dry_run: bool,
    },
    /// 이름이나 별칭으로 대상을 엽니다
    Open {
        /// 프로젝트 이름 또는 별칭 (생략하면 목록에서 선택합니다)
        name: Option<String>,
        /// 앱을 실행하지 않고 요청만 표시합니다
        #[arg(long)]
        dry_run: bool,
    },
    /// 누락된 저장소를 복제합니다 (이름 생략 시 전체)
    Clone {
        /// 프로젝트 이름 또는 별칭 (생략하면 전체)
        name: Option<String>,
        #[command(flatten)]
        options: RestoreOptions,
    },
    /// 장치를 초기화하고 공통 목록과 저장소를 복원합니다
    Bootstrap {
        /// 가져올 projects.toml 파일 또는 그 파일이 있는 폴더
        #[arg(long = "from", alias = "import")]
        from: Option<PathBuf>,
        /// 처음 설정하는 장치의 개발 루트 (기본값 ~/dev)
        #[arg(long)]
        root: Option<PathBuf>,
        /// 처음 설정하는 장치의 편집기 (기본값 code)
        #[arg(long)]
        editor: Option<String>,
        #[command(flatten)]
        options: RestoreOptions,
    },
    /// 공통 도구와 등록 대상을 점검하고 선택적으로 복구합니다
    Doctor {
        /// 프로젝트 이름 또는 별칭 (생략하면 전체)
        name: Option<String>,
        /// 결과를 JSON으로 출력합니다
        #[arg(long)]
        json: bool,
        /// 개발 루트 생성, 빠진 복제 주소(remote) 추가, 누락된 저장소 복제 계획을 표시합니다
        #[arg(long)]
        fix: bool,
        /// --fix 계획을 실제 적용합니다
        #[arg(long, requires = "fix", conflicts_with = "dry_run")]
        apply: bool,
        /// 변경 없이 --fix 계획만 표시합니다 (기본값)
        #[arg(long, requires = "fix")]
        dry_run: bool,
        /// HTTPS 대신 지정한 로컬 미러에서 복제합니다
        #[arg(long, requires = "fix")]
        mirror_dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum Github {
    /// GitHub CLI 설치와 github.com의 활성 계정 인증을 점검합니다
    Doctor,
    /// origin에 연결된 저장소의 공개 범위와 기본 브랜치를 확인합니다
    Repo {
        /// 프로젝트 이름 또는 별칭
        project: String,
    },
    /// 열린 PR을 최대 100개 조회합니다
    Prs {
        /// 프로젝트 이름 또는 별칭
        project: String,
    },
    /// 번호로 지정한 PR의 상태와 브랜치를 확인합니다
    Pr {
        /// 프로젝트 이름 또는 별칭
        project: String,
        /// PR 번호
        number: std::num::NonZeroU32,
    },
    /// 지정한 PR의 CI 검사 결과를 확인합니다
    Checks {
        /// 프로젝트 이름 또는 별칭
        project: String,
        /// PR 번호
        number: std::num::NonZeroU32,
    },
    /// 열린 이슈를 최대 100개 조회합니다
    Issues {
        /// 프로젝트 이름 또는 별칭
        project: String,
    },
}

#[derive(clap::Args)]
pub struct OrcaTarget {
    /// dev에 등록한 프로젝트 이름 또는 별칭
    pub project: String,
    /// 후보 중 사용할 Orca 등록 ID
    #[arg(long)]
    pub repo_id: Option<String>,
}

#[derive(Subcommand)]
pub enum Orca {
    /// 로컬 Orca CLI와 런타임의 등록 목록 접근을 점검합니다
    Doctor,
    /// 프로젝트의 실제 경로로 Orca 등록을 찾습니다
    Status(OrcaTarget),
    /// 선택한 등록에 연결된 작업 공간 ID, 경로와 브랜치를 표시합니다
    Workspaces(OrcaTarget),
    /// 작업 공간 열기를 미리 봅니다. 실제 요청에는 --apply가 필요합니다
    Activate {
        #[command(flatten)]
        target: OrcaTarget,
        /// workspaces에 표시된 ID, 경로 또는 브랜치
        workspace: String,
        #[command(flatten)]
        mode: Mode,
    },
}

#[derive(Subcommand)]
pub enum Git {
    /// 이름을 생략하면 전체 목록의 로컬 상태를 봅니다
    Status {
        /// 프로젝트 이름 또는 별칭 (생략하면 전체)
        name: Option<String>,
    },
    /// 깨끗한 추적 브랜치를 fetch 후 fast-forward 합니다
    Sync {
        /// 프로젝트 이름 또는 별칭 (생략하면 전체)
        name: Option<String>,
        #[command(flatten)]
        mode: Mode,
    },
}

#[derive(clap::Args)]
pub struct BranchTarget {
    /// 프로젝트 이름 또는 별칭
    pub name: String,
    /// 로컬 브랜치 이름
    pub branch: String,
    #[command(flatten)]
    pub mode: Mode,
}

#[derive(Subcommand)]
pub enum Branch {
    /// 로컬 브랜치와 체크아웃 경로를 봅니다
    List {
        /// 프로젝트 이름 또는 별칭
        name: String,
    },
    /// 현재 커밋에서 로컬 브랜치를 만듭니다. 전환하지 않으며 작업 파일은 그대로 둡니다
    Create(BranchTarget),
    /// 기존 로컬 브랜치로 전환합니다
    Switch(BranchTarget),
    /// 병합되었고 사용 중이지 않은 로컬 브랜치를 삭제합니다
    Delete(BranchTarget),
}

#[derive(Subcommand)]
pub enum Worktree {
    /// 기본 및 연결 워크트리 경로와 브랜치를 봅니다
    List {
        /// 프로젝트 이름 또는 별칭
        name: String,
    },
    /// 기존 브랜치 또는 --new로 새 브랜치를 연결합니다
    Add {
        /// 프로젝트 이름 또는 별칭
        name: String,
        /// 새로 만들 워크트리 폴더 (기존 상위 폴더 아래, .. 사용 불가)
        path: PathBuf,
        /// 연결할 브랜치 이름
        branch: String,
        /// 현재 커밋에서 새 브랜치를 만들어 연결합니다
        #[arg(long)]
        new: bool,
        #[command(flatten)]
        mode: Mode,
    },
    /// 브랜치를 보존하고 깨끗한 연결 워크트리만 제거합니다
    Remove {
        /// 프로젝트 이름 또는 별칭
        name: String,
        /// 제거할 연결 워크트리의 폴더
        path: PathBuf,
        #[command(flatten)]
        mode: Mode,
    },
}

#[derive(clap::ValueEnum, Clone, Copy)]
pub enum Shell {
    Powershell,
    Zsh,
}

#[derive(Subcommand)]
pub enum Config {
    /// 현재 실행 설정과 출처를 표시합니다 (기본값)
    Show,
    /// 장치 실행 설정 전체를 교체합니다
    Set {
        /// 이 이름을 PROJECT에 추가하는 서버로 등록합니다 (모노레포 하위 앱 등)
        #[arg(long)]
        project: Option<String>,
        /// 실행할 프로그램 이름 또는 절대 경로 (Windows에서는 .exe)
        #[arg(long, required_unless_present = "compose")]
        program: Option<String>,
        /// 프로그램에 전달할 인자 하나 (순서대로 여러 번 지정합니다)
        #[arg(long = "arg", allow_hyphen_values = true)]
        args: Vec<String>,
        /// docker compose 서비스로 실행합니다 (cwd의 compose 파일 사용)
        #[arg(long, value_name = "SERVICE", conflicts_with_all = ["program", "args"])]
        compose: Option<String>,
        /// 작업 폴더 (프로젝트 기준 상대 경로 또는 절대 경로, 기본값은 프로젝트 폴더)
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// 서버가 열 TCP 포트. 열릴 때까지 기동을 기다립니다 (compose에서는 표시용)
        #[arg(long)]
        port: Option<u16>,
        /// 기동을 기다리는 최대 시간(초, 1~3600, 기본 20)
        #[arg(long, value_name = "SECS")]
        startup_timeout: Option<u16>,
        /// 변경하지 않고 결과만 확인합니다
        #[arg(long)]
        dry_run: bool,
    },
    /// 장치 설정을 해제합니다 (프로젝트는 자동 감지로, 추가 서버는 삭제)
    Unset {
        /// 변경하지 않고 결과만 확인합니다
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum Env {
    /// 설정한 키를 값 없이 표시합니다
    List {
        /// 프로젝트 이름·별칭 또는 추가 서버 이름
        name: String,
    },
    /// 터미널에서는 숨김 입력을, 파이프에서는 표준입력을 사용합니다
    Set {
        /// 프로젝트 이름·별칭 또는 추가 서버 이름
        name: String,
        /// 환경 변수 이름
        key: String,
        /// 값을 파이프나 입력 리디렉션으로만 받습니다
        #[arg(long)]
        stdin: bool,
        /// 변경하지 않고 결과만 확인합니다
        #[arg(long)]
        dry_run: bool,
    },
    /// 환경 변수를 삭제합니다
    #[command(visible_alias = "unset")]
    Remove {
        /// 프로젝트 이름·별칭 또는 추가 서버 이름
        name: String,
        /// 환경 변수 이름
        key: String,
        /// 변경하지 않고 결과만 확인합니다
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(clap::Args)]
pub struct Members {
    /// 그룹 이름
    pub name: String,
    /// 그룹에 넣을 프로젝트나 추가 서버 이름 (시작할 순서대로)
    #[arg(required = true)]
    pub projects: Vec<String>,
    /// 변경하지 않고 결과만 확인합니다
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand)]
pub enum Workspace {
    /// 그룹과 멤버를 나열합니다
    List,
    /// 그룹의 멤버를 표시합니다
    Show {
        /// 그룹 이름
        name: String,
    },
    /// 그룹을 만듭니다
    Create(Members),
    /// 멤버 목록 전체를 교체합니다
    Edit(Members),
    /// 그룹을 삭제합니다 (프로젝트와 서버 설정은 보존)
    #[command(visible_alias = "delete")]
    Remove(GroupTarget),
    /// 그룹의 서버를 순서대로 시작합니다. 하나라도 실패하면 이번에 시작한 서버를 종료합니다
    Up(GroupTarget),
    /// 이 그룹이 시작한 서버만 종료합니다
    Down(GroupTarget),
    /// 이 그룹이 시작한 서버를 재시작하고 중지된 서버를 시작합니다
    Restart(GroupTarget),
    /// 그룹 멤버의 서버 상태와 시작한 그룹을 표시합니다
    Status {
        /// 그룹 이름
        name: String,
    },
}

#[derive(clap::Args)]
pub struct GroupTarget {
    /// 그룹 이름
    pub name: String,
    /// 실행·종료 없이 계획을 확인합니다
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(clap::Args)]
pub struct ServerTarget {
    /// 프로젝트 이름·별칭 또는 추가 서버 이름 (생략하면 현재 폴더의 프로젝트)
    pub name: Option<String>,
    /// 실행·종료 없이 계획을 확인합니다
    #[arg(long)]
    pub dry_run: bool,
}

pub fn interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

pub fn prompt(label: &str) -> Result<String> {
    print!("{label} ");
    io::stdout()
        .flush()
        .map_err(|e| Error::run(e.to_string()))?;
    let mut answer = String::new();
    if io::stdin()
        .read_line(&mut answer)
        .map_err(|e| Error::run(e.to_string()))?
        == 0
    {
        return Err(Error::run("입력이 종료되었습니다."));
    }
    Ok(answer.trim().to_owned())
}

pub fn select_target(catalog: &Catalog) -> Result<String> {
    if catalog.projects.is_empty() {
        return Err(Error::config(
            "등록된 대상이 없습니다. projects.toml에 대상을 추가하세요.",
        ));
    }
    let mut query = String::new();
    loop {
        let choices: Vec<_> = catalog
            .projects
            .iter()
            .filter(|(key, p)| {
                key.to_lowercase().contains(&query)
                    || p.aliases.iter().any(|a| a.to_lowercase().contains(&query))
            })
            .collect();
        for (i, (name, p)) in choices.iter().enumerate() {
            println!(
                "{:>3}. {}  {}  {}",
                i + 1,
                name,
                p.kind,
                catalog.path(name).display()
            );
        }
        if choices.is_empty() {
            println!("일치하는 대상이 없습니다.");
        }
        let value = prompt("번호, 이름 또는 검색어 (빈 입력은 전체 목록, Ctrl+C로 취소):")?;
        if let Ok(i) = value.parse::<usize>()
            && let Some((name, _)) = i.checked_sub(1).and_then(|i| choices.get(i))
        {
            return Ok((*name).clone());
        }
        if let Ok((name, _)) = catalog.lookup(&value) {
            return Ok(name.to_owned());
        }
        query = value.to_lowercase();
    }
}

#[cfg(test)]
mod tests {
    use clap::{Command, CommandFactory};

    fn undescribed(command: &Command, path: &str, missing: &mut Vec<String>) {
        for arg in command.get_arguments().filter(|a| !a.is_hide_set()) {
            if arg.get_help().is_none() {
                missing.push(format!("{path} <{}>", arg.get_id()));
            }
        }
        for child in command.get_subcommands().filter(|c| !c.is_hide_set()) {
            let path = format!("{path} {}", child.get_name());
            if child.get_about().is_none() {
                missing.push(path.clone());
            }
            undescribed(child, &path, missing);
        }
    }

    #[test]
    fn every_command_and_argument_is_described() {
        let mut missing = Vec::new();
        undescribed(&super::Cli::command(), "dev", &mut missing);
        assert!(missing.is_empty(), "설명 누락:\n{}", missing.join("\n"));
    }
}
