use dev_cli::update;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::{
    env,
    ffi::OsString,
    path::PathBuf,
    process::{Command, Stdio},
};
use update::{Action, Source, State};

#[derive(Parser)]
#[command(
    name = "dev-install",
    version,
    about = "서명된 dev-cli 패키지를 독립된 폴더에 설치합니다"
)]
struct Installer {
    /// 새로 만들 설치 폴더
    prefix: PathBuf,
    /// 압축을 푼 패키지 폴더 (기본값은 설치 프로그램의 폴더)
    #[arg(long)]
    package: Option<PathBuf>,
    /// SHA256SUMS, SHA256SUMS.sig와 이 설치기의 ZIP을 받은 폴더. 설치 전에 서명과 ZIP 체크섬을 검증합니다
    #[arg(long, value_name = "DIR")]
    release: Option<PathBuf>,
    /// 격리된 로컬 업데이트 소스 (시험용)
    #[arg(long, requires = "public_key")]
    local_source: Option<PathBuf>,
    /// 로컬 배포자의 Ed25519 공개 키 (64자리 hex)
    #[arg(long, requires = "local_source")]
    public_key: Option<String>,
}
#[derive(Parser)]
#[command(name = "dev", bin_name = "dev")]
struct Managed {
    #[command(subcommand)]
    command: Commands,
}
#[derive(Subcommand)]
enum Commands {
    /// 설치 버전을 확인하거나 갱신합니다
    Update {
        #[command(subcommand)]
        action: Option<Action>,
    },
}
fn run() -> Result<i32> {
    let exe = env::current_exe()?;
    let root = exe.parent().context("설치 폴더 누락")?;
    if exe.file_stem().is_some_and(|n| n == "dev-install") {
        let args = Installer::parse();
        let prefix = std::path::absolute(args.prefix)?;
        let package = args.package.unwrap_or_else(|| root.into()).canonicalize()?;
        let source = match (args.local_source, args.public_key) {
            (Some(directory), Some(public_key)) => Source::Local {
                directory: directory.canonicalize()?,
                public_key,
            },
            (None, None) => Source::Github,
            _ => bail!("로컬 소스와 공개 키가 모두 필요합니다"),
        };
        if let Some(release) = args.release {
            update::verify_release(&release.canonicalize()?, &source)?;
            println!("서명 확인 SHA256SUMS");
        }
        update::install(&prefix, &package, source)?;
        println!("설치 완료 {}", prefix.display());
        return Ok(0);
    }
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|s| s == "update") {
        let Commands::Update { action } = Managed::parse().command;
        update::update(root, action.unwrap_or(Action::Check))?;
        return Ok(0);
    }
    let state = State::load(root)?;
    if state.due() {
        let mut cmd = Command::new(&exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        // Only the detached worker takes the update lock or contacts GitHub.
        let _ = cmd
            .args(["update", "scheduled"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    let mut app = Command::new(state.active.path(root)?);
    app.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(app.exec()).context("실행 실패. dev update rollback으로 복구하세요")
    }
    #[cfg(not(unix))]
    {
        Ok(app
            .status()
            .context("실행 실패. dev update rollback으로 복구하세요")?
            .code()
            .unwrap_or(1))
    }
}
fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
    }
}
