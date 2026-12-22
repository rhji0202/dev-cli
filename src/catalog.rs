use crate::{Error, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fmt, fs,
    path::{Path, PathBuf},
};

pub fn home() -> Result<PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| Error::config(format!("{key}에 절대 홈 경로가 필요합니다.")))
}

pub fn config_dir() -> Result<PathBuf> {
    match env::var_os("DEV_CONFIG_DIR") {
        Some(dir) if dir.is_empty() => Err(Error::config("DEV_CONFIG_DIR가 비어 있습니다.")),
        Some(dir) => std::path::absolute(dir).map_err(|e| Error::config(e.to_string())),
        None => Ok(home()?.join(".config").join("dev")),
    }
}

pub fn portable_path(value: &str) -> Result<PathBuf> {
    if value.is_empty() || value.starts_with(['/', '\\']) {
        return Err(Error::config(format!("상대 경로가 필요합니다: {value:?}")));
    }
    let mut path = PathBuf::new();
    for part in value.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".."
            || part.ends_with(['.', ' '])
            || part.contains([':', '<', '>', '"', '|', '?', '*'])
            || part.chars().any(char::is_control)
        {
            return Err(Error::config(format!(
                "이식 가능한 상대 경로가 필요합니다: {value:?}"
            )));
        }
        path.push(part);
    }
    if path.as_os_str().is_empty() {
        path.push(".");
    }
    Ok(path)
}

pub fn device_path(value: &Path, root: Option<&Path>) -> Result<PathBuf> {
    if value.as_os_str().is_empty() {
        return Err(Error::config("경로가 비어 있습니다."));
    }
    if value.is_absolute() {
        return Ok(value.to_owned());
    }
    if let Ok(rest) = value.strip_prefix("~") {
        return Ok(home()?.join(rest));
    }
    match root {
        Some(root) => Ok(root.join(portable_path(
            value
                .to_str()
                .ok_or_else(|| Error::config("경로에 UTF-8 문자가 필요합니다."))?,
        )?)),
        None => Err(Error::config(format!(
            "절대 경로 또는 ~/ 경로가 필요합니다: {}",
            value.display()
        ))),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Repo,
    Workspace,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Repo => "repo",
            Self::Workspace => "workspace",
        })
    }
}

pub fn workspace_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("code-workspace"))
}

impl Kind {
    pub fn check(self, path: &Path) -> std::result::Result<(), String> {
        let meta = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        match self {
            Self::Repo if meta.is_dir() => Ok(()),
            Self::Workspace if meta.is_file() && workspace_path(path) => fs::File::open(path)
                .map(drop)
                .map_err(|e| format!("{}: {e}", path.display())),
            _ => Err(format!(
                "{} 유형과 경로가 일치하지 않습니다: {}",
                self,
                path.display()
            )),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub kind: Kind,
    pub path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projects {
    pub version: u32,
    #[serde(default)]
    pub projects: BTreeMap<String, Project>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Local {
    pub root: PathBuf,
    pub editor: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub paths: BTreeMap<String, PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub legacy_paths: BTreeMap<String, Vec<PathBuf>>,
}

pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let contents = fs::read_to_string(path).map_err(|e| {
        Error::config(format!(
            "{}: {e}. dev init 또는 설정 경로를 확인하세요.",
            path.display()
        ))
    })?;
    toml::from_str(contents.trim_start_matches('\u{feff}')).map_err(|e| {
        Error::config(format!(
            "{}: TOML 형식 오류 (위치 {:?})",
            path.display(),
            e.span()
        ))
    })
}

pub fn valid_tool(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._+".contains(&c))
}

pub fn check_editor(value: &str) -> Result<()> {
    if valid_tool(value) || (Path::new(value).is_absolute() && !value.chars().any(char::is_control))
    {
        Ok(())
    } else {
        Err(Error::config(
            "editor에는 프로그램 이름 또는 실행 파일의 절대 경로 하나를 지정하세요.",
        ))
    }
}

pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s == s.trim() && !s.starts_with('-') && !s.chars().any(char::is_control)
}

// Two paths name the same folder if their identities match, whatever their spelling or links.
#[cfg(windows)]
fn folder_identity(path: &Path) -> Option<PathBuf> {
    // This resolves junctions and yields the on-disk case with a \\?\ prefix.
    fs::canonicalize(path).ok()
}
#[cfg(unix)]
fn folder_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

pub struct Catalog {
    pub projects: BTreeMap<String, Project>,
    names: BTreeMap<String, String>,
    pub root: PathBuf,
    pub editor: String,
    paths: BTreeMap<String, PathBuf>,
    pub legacy: BTreeMap<String, Vec<PathBuf>>,
}

impl Catalog {
    pub fn load() -> Result<Self> {
        let dir = config_dir()?;
        Self::parse(&dir, &crate::storage::snapshot(&dir)?)
    }

    pub fn parse(dir: &Path, files: &crate::storage::Snapshot) -> Result<Self> {
        let parse_err = |name: &str, _: toml::de::Error| {
            Error::config(format!(
                "{}: TOML 형식과 필드를 확인하세요.",
                dir.join(name).display()
            ))
        };
        let projects = toml::from_str(files.shared.trim_start_matches('\u{feff}'))
            .map_err(|e| parse_err("projects.toml", e))?;
        let local = toml::from_str(files.local.trim_start_matches('\u{feff}'))
            .map_err(|e| parse_err("local.toml", e))?;
        Self::build(projects, local).map_err(|e| {
            Error::config(format!(
                "{} (projects.toml / local.toml): {}",
                dir.display(),
                e.message
            ))
        })
    }

    pub fn build(shared: Projects, local: Local) -> Result<Self> {
        if shared.version != 1 {
            return Err(Error::config(format!(
                "지원하지 않는 version: {}",
                shared.version
            )));
        }
        let mut names = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let root = device_path(&local.root, None)?;
        check_editor(&local.editor)?;
        for (name, project) in &shared.projects {
            for id in std::iter::once(name).chain(&project.aliases) {
                if !valid_name(id) {
                    return Err(Error::config(format!("잘못된 이름 또는 별칭: {id:?}")));
                }
                if let Some(other) = names.insert(id.to_lowercase(), name.clone()) {
                    return Err(Error::config(format!(
                        "이름 또는 별칭 충돌: {id} ({other}, {name})"
                    )));
                }
            }
            if let Some(tool) = project.tools.iter().find(|t| !valid_tool(t)) {
                return Err(Error::config(format!(
                    "{name}.tools: 잘못된 프로그램 이름 {tool:?}"
                )));
            }
            if let Some(url) = &project.remote
                && (project.kind != Kind::Repo || crate::remote::https(url).is_none())
            {
                return Err(Error::config(
                    "repo의 remote에 자격 증명 없는 HTTPS 저장소 주소가 필요합니다.",
                ));
            }
            let path = portable_path(&project.path)?;
            paths.insert(name.clone(), root.join(path));
        }
        let resolve = |id: &str| -> Result<String> {
            names
                .get(&id.to_lowercase())
                .filter(|n| n.to_lowercase() == id.to_lowercase())
                .cloned()
                .ok_or_else(|| {
                    Error::config(format!("local.toml에 등록되지 않은 프로젝트 이름: {id}"))
                })
        };
        let mut overridden = BTreeSet::new();
        for (id, value) in local.paths {
            let name = resolve(&id)?;
            if !overridden.insert(name.clone()) {
                return Err(Error::config(format!("paths.{id} 중복")));
            }
            paths.insert(name, device_path(&value, Some(&root))?);
        }
        let mut legacy = BTreeMap::new();
        for (id, values) in local.legacy_paths {
            let resolved = values
                .iter()
                .map(|p| device_path(p, Some(&root)))
                .collect::<Result<Vec<_>>>()?;
            if legacy.insert(resolve(&id)?, resolved).is_some() {
                return Err(Error::config(format!("legacy_paths.{id} 중복")));
            }
        }
        Ok(Self {
            projects: shared.projects,
            names,
            root,
            editor: local.editor,
            paths,
            legacy,
        })
    }

    pub fn path(&self, name: &str) -> &Path {
        &self.paths[name]
    }

    /// The registered repository that contains the current folder, innermost first.
    pub fn current(&self) -> Result<&str> {
        let shown = env::current_dir().map_err(|e| Error::run(format!("현재 폴더: {e}")))?;
        let folder = fs::canonicalize(&shown)
            .map_err(|e| Error::run(format!("{}: {e}", shown.display())))?;
        let folders: Vec<_> = folder.ancestors().map(folder_identity).collect();
        let mut nearest = folders.len();
        let mut found = Vec::new();
        for (name, project) in &self.projects {
            if project.kind != Kind::Repo {
                continue;
            }
            let Some(id) = folder_identity(self.path(name)) else {
                continue;
            };
            let Some(distance) = folders.iter().position(|f| f.as_ref() == Some(&id)) else {
                continue;
            };
            if distance < nearest {
                nearest = distance;
                found.clear();
            }
            if distance == nearest {
                found.push(name.as_str());
            }
        }
        match found[..] {
            [name] => Ok(name),
            [] => Err(Error::config(format!(
                "현재 폴더는 등록된 프로젝트가 아닙니다: {}. 이름을 지정하거나 저장소를 dev add로 등록하세요.",
                shown.display()
            ))),
            _ => Err(Error::config(format!(
                "현재 폴더가 여러 이름으로 등록되어 있습니다: {}. 이름을 지정하세요.",
                found.join(", ")
            ))),
        }
    }

    pub fn owner(&self, name: &str) -> Option<&str> {
        self.names.get(&name.to_lowercase()).map(String::as_str)
    }

    pub fn lookup(&self, value: &str) -> Result<(&str, &Project)> {
        let id = value.to_lowercase();
        if let Some(name) = self.names.get(&id) {
            return Ok((name, &self.projects[name]));
        }
        let mut candidates: Vec<_> = self
            .names
            .keys()
            .map(|key| (strsim::levenshtein(&id, key), key.as_str()))
            .collect();
        candidates.sort_unstable();
        let suggestions = candidates
            .into_iter()
            .take(3)
            .map(|(_, key)| key)
            .collect::<Vec<_>>()
            .join(", ");
        Err(Error::config(format!(
            "미등록 이름: {value:?}. 후보: {suggestions}. dev list로 확인하세요."
        )))
    }

    pub fn list(&self) {
        println!("이름\t별칭\t유형\t존재\t경로");
        for (name, p) in &self.projects {
            let path = self.path(name);
            let exists = match path.try_exists() {
                Ok(true) => "있음",
                Ok(false) => "없음",
                Err(_) => "확인 실패",
            };
            println!(
                "{}\t{}\t{}\t{}\t{}",
                name,
                p.aliases.join(", "),
                p.kind,
                exists,
                path.display()
            );
        }
        if self.projects.is_empty() {
            println!("등록된 대상이 없습니다. projects.toml에 추가하세요.");
        }
    }
}
