use anyhow::{Context, Result, bail, ensure};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const REPO: &str = "github.com/rhji0202/dev-cli";
const KEY: &str = include_str!("../release/public-key.hex");
const MAX: usize = 64 << 20;
const STATE: &str = "installation.json";
pub const DAY: u64 = 86400;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn target() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("x86_64-pc-windows-msvc"),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
        _ => bail!("지원하지 않는 OS 또는 아키텍처"),
    }
}
fn check_path(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "절대 경로가 필요합니다");
    for entry in path.ancestors() {
        ensure!(
            !entry
                .components()
                .any(|c| c == std::path::Component::ParentDir),
            "상위 경로 이동 거부"
        );
        let m = fs::symlink_metadata(entry)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(m.file_attributes() & 0x400 == 0, "연결 경로 거부");
        }
        ensure!(!m.is_symlink(), "연결 경로 거부");
    }
    Ok(())
}
fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    check_path(path)?;
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit as u64,
        "파일 종류 또는 크기 오류"
    );
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "파일 크기 초과");
    Ok(bytes)
}
fn flush_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    version: Version,
    target: String,
    size: usize,
    sha256: String,
}
impl Manifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.target == target()?
                && self.version.pre.is_empty()
                && self.version.build.is_empty(),
            "플랫폼 또는 버전 오류"
        );
        ensure!(
            (1..=MAX).contains(&self.size)
                && self.sha256.len() == 64
                && self
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "체크섬 또는 크기 오류"
        );
        Ok(())
    }
    pub fn path(&self, root: &Path) -> Result<PathBuf> {
        self.validate()?;
        Ok(root.join(format!(
            "app-{}{}",
            self.sha256,
            std::env::consts::EXE_SUFFIX
        )))
    }
    fn check(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() == self.size && hex::encode(Sha256::digest(bytes)) == self.sha256,
            "다운로드 크기 또는 SHA-256 불일치"
        );
        let matches = if cfg!(windows) {
            bytes.get(0..2) == Some(b"MZ")
                && bytes.get(60..64).is_some_and(|v| {
                    let n = u32::from_le_bytes(v.try_into().unwrap()) as usize;
                    bytes.get(n..n.saturating_add(6)) == Some(b"PE\0\0\x64\x86")
                })
        } else {
            let arch: u32 = if cfg!(target_arch = "aarch64") {
                0x0100000c
            } else {
                0x01000007
            };
            bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
                && bytes.get(4..8) == Some(&arch.to_le_bytes())
        };
        ensure!(matches, "실행 파일 OS 또는 CPU 헤더 오류");
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum Source {
    Github,
    Local {
        directory: PathBuf,
        public_key: String,
    },
}
impl Source {
    fn key(&self) -> &str {
        match self {
            Self::Github => KEY.trim(),
            Self::Local { public_key, .. } => public_key,
        }
    }
    fn bytes(&self, tag: Option<&str>, file: &str, limit: usize) -> Result<Vec<u8>> {
        match self {
            Self::Local { directory, .. } => read(&directory.join(file), limit),
            Self::Github => gh(
                &[
                    "release",
                    "download",
                    tag.context("태그 누락")?,
                    "-R",
                    REPO,
                    "-p",
                    file,
                    "-O",
                    "-",
                ],
                limit,
            ),
        }
    }
    fn tag(&self) -> Result<Option<String>> {
        if matches!(self, Self::Local { .. }) {
            return Ok(None);
        }
        let bytes = gh(
            &[
                "release", "view", "-R", REPO, "--json", "tagName", "--jq", ".tagName",
            ],
            128,
        )?;
        let tag = std::str::from_utf8(&bytes)?.trim();
        let v = Version::parse(tag.strip_prefix('v').context("릴리스 태그 오류")?)?;
        ensure!(
            v.pre.is_empty() && v.build.is_empty(),
            "정식 릴리스 태그가 필요합니다"
        );
        Ok(Some(tag.into()))
    }
    fn manifest(&self, tag: Option<&str>) -> Result<Manifest> {
        let name = format!("manifest-{}.json", target()?);
        let bytes = self.bytes(tag, &name, 4096)?;
        let sig = self.bytes(tag, &format!("{name}.sig"), 256)?;
        let key = VerifyingKey::from_bytes(
            &hex::decode(self.key())?
                .try_into()
                .map_err(|_| anyhow::anyhow!("공개 키 길이 오류"))?,
        )?;
        key.verify_strict(
            &bytes,
            &Signature::from_slice(&hex::decode(std::str::from_utf8(&sig)?.trim())?)?,
        )
        .context("릴리스 서명 오류")?;
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        manifest.validate()?;
        ensure!(
            tag.is_none_or(|t| t == format!("v{}", manifest.version)),
            "태그와 서명 버전 불일치"
        );
        Ok(manifest)
    }
    fn stage(&self, root: &Path, tag: Option<&str>, m: &Manifest) -> Result<()> {
        let path = m.path(root)?;
        if path.try_exists()? {
            m.check(&read(&path, MAX)?)?;
        } else {
            let bytes = self.bytes(
                tag,
                &format!("dev-{}{}", target()?, std::env::consts::EXE_SUFFIX),
                m.size,
            )?;
            m.check(&bytes)?;
            let mut tmp = tempfile::NamedTempFile::new_in(root)?;
            tmp.write_all(&bytes)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tmp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o700))?;
            }
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&path)?;
            flush_dir(root)?;
        }
        health(root, m)
    }
}
fn gh(args: &[&str], limit: usize) -> Result<Vec<u8>> {
    let path = std::env::var_os("PATH").context("gh PATH 누락")?;
    let tool = std::env::split_paths(&path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(if cfg!(windows) { "gh.exe" } else { "gh" }))
        .find(|p| p.is_file())
        .context("GitHub CLI가 필요합니다")?;
    let mut cmd = Command::new(&tool);
    cmd.args(args)
        .current_dir(tool.parent().unwrap())
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env_remove("GH_DEBUG");
    let out = crate::process::capture_streams(&mut cmd, Duration::from_secs(90), limit + 1, 0)
        .map_err(anyhow::Error::msg)?;
    ensure!(
        out.status.success(),
        "비공개 GitHub 릴리스 접근 실패. 연결 및 gh auth status를 확인하세요"
    );
    ensure!(out.stdout.len() <= limit, "응답 크기 초과");
    Ok(out.stdout)
}
fn health(root: &Path, m: &Manifest) -> Result<()> {
    let mut cmd = Command::new(m.path(root)?);
    let out = crate::process::capture_streams(cmd.arg("--version"), Duration::from_secs(8), 128, 0)
        .map_err(anyhow::Error::msg)?;
    ensure!(
        out.status.success()
            && std::str::from_utf8(&out.stdout)?.trim() == format!("dev {}", m.version),
        "버전 실행 점검 실패"
    );
    Ok(())
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    source: Source,
    pub active: Manifest,
    previous: Option<Manifest>,
    pub auto: bool,
    last_attempt: u64,
}
impl State {
    pub fn load(root: &Path) -> Result<Self> {
        let s: Self = serde_json::from_slice(&read(&root.join(STATE), 16384)?)?;
        s.active.validate()?;
        Ok(s)
    }
    fn save(&self, root: &Path) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(root.join(STATE))?;
        flush_dir(root)
    }
    pub fn due(&self) -> bool {
        self.auto && now().saturating_sub(self.last_attempt) >= DAY
    }
}
pub fn install(prefix: &Path, package: &Path, source: Source) -> Result<()> {
    ensure!(!prefix.try_exists()?, "새 설치 폴더를 지정하세요");
    let parent = prefix.parent().context("설치 상위 폴더가 필요합니다")?;
    check_path(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".dev-install-")
        .tempdir_in(parent)?;
    let feed = Source::Local {
        directory: package.into(),
        public_key: source.key().into(),
    };
    let m = feed.manifest(None)?;
    feed.stage(stage.path(), None, &m)?;
    fs::copy(
        std::env::current_exe()?,
        stage
            .path()
            .join(format!("dev{}", std::env::consts::EXE_SUFFIX)),
    )?;
    File::create_new(stage.path().join("install.lock"))?.sync_all()?;
    State {
        source,
        active: m,
        previous: None,
        auto: false,
        last_attempt: 0,
    }
    .save(stage.path())?;
    ensure!(!prefix.try_exists()?, "설치 폴더가 이미 존재합니다");
    crate::move_new(stage.path(), prefix)?;
    flush_dir(parent)
}
#[derive(clap::Subcommand)]
pub enum Action {
    /// 서명된 최신 정식 버전 확인
    Check,
    /// 검증 후 활성 버전 교체
    Apply,
    /// 직전 버전 복구 및 자동 업데이트 끄기
    Rollback,
    /// 명령 실행 시 하루 한 번 백그라운드 업데이트
    Auto {
        #[arg(value_enum)]
        mode: Switch,
    },
    #[command(hide = true)]
    Scheduled,
}
#[derive(Clone, clap::ValueEnum)]
pub enum Switch {
    On,
    Off,
}

pub fn update(root: &Path, action: Action) -> Result<()> {
    let lock_path = root.join("install.lock");
    check_path(&lock_path)?;
    let lock = File::options().read(true).write(true).open(lock_path)?;
    lock.try_lock()
        .context("다른 업데이트 작업이 실행 중입니다")?;
    let mut s = State::load(root)?;
    match action {
        Action::Auto { mode } => {
            s.auto = matches!(mode, Switch::On);
            s.last_attempt = 0;
            s.save(root)?;
            println!("자동 업데이트 {}", s.auto);
        }
        Action::Rollback => {
            let old = s.previous.as_ref().context("복구할 직전 버전이 없습니다")?;
            old.check(&read(&old.path(root)?, MAX)?)?;
            health(root, old)?;
            s.active = s.previous.take().unwrap();
            s.auto = false;
            s.save(root)?;
            println!("복구 {}", s.active.version);
        }
        Action::Check | Action::Apply | Action::Scheduled => {
            if matches!(action, Action::Scheduled) {
                if !s.due() {
                    return Ok(());
                }
                s.last_attempt = now();
                s.save(root)?;
            }
            let tag = s.source.tag()?;
            let next = s.source.manifest(tag.as_deref())?;
            println!("현재 {} / 배포 {}", s.active.version, next.version);
            if matches!(action, Action::Check) || next.version <= s.active.version {
                return Ok(());
            }
            s.source.stage(root, tag.as_deref(), &next)?;
            s.previous = Some(std::mem::replace(&mut s.active, next));
            s.save(root)?;
        }
    }
    Ok(())
}

pub fn standalone(action: Option<Action>) -> Result<()> {
    ensure!(
        matches!(action, None | Some(Action::Check)),
        "적용·복구·자동 설정에는 dev-install로 설치한 dev를 사용하세요"
    );
    let source = Source::Github;
    let tag = source.tag()?;
    let manifest = source.manifest(tag.as_deref())?;
    println!(
        "현재 {} / 배포 {}",
        env!("CARGO_PKG_VERSION"),
        manifest.version
    );
    Ok(())
}
