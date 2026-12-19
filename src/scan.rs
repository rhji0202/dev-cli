use crate::{
    Error, Result,
    catalog::{self, Catalog, Kind},
    git, init, platform,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub fn basename(path: &Path, kind: Kind) -> Result<&str> {
    let name = match kind {
        Kind::Repo => path.file_name(),
        Kind::Workspace => path.file_stem(),
    };
    name.and_then(|n| n.to_str())
        .ok_or_else(|| Error::config(format!("이름을 정할 수 없습니다: {}", path.display())))
}

pub fn validate(
    path: &Path,
    git: &mut Option<std::result::Result<PathBuf, String>>,
) -> Result<(PathBuf, Kind)> {
    let actual =
        fs::canonicalize(path).map_err(|e| Error::run(format!("{}: {e}", path.display())))?;
    if actual.is_dir() {
        let program = git
            .get_or_insert_with(|| platform::find_tool("git"))
            .as_ref()
            .map_err(|e| Error::run(e.clone()))?;
        git::root(program, &actual).map_err(Error::run)?;
        Ok((actual, Kind::Repo))
    } else {
        Kind::Workspace.check(path).map_err(Error::run)?;
        let data =
            fs::read_to_string(path).map_err(|e| Error::run(format!("{}: {e}", path.display())))?;
        let options = jsonc_parser::ParseOptions {
            allow_comments: true,
            allow_trailing_commas: true,
            allow_loose_object_property_names: false,
            allow_missing_commas: false,
            allow_single_quoted_strings: false,
            allow_hexadecimal_numbers: false,
            allow_unary_plus_numbers: false,
        };
        let value: Value =
            jsonc_parser::parse_to_serde_value(data.trim_start_matches('\u{feff}'), &options)
                .map_err(|e| Error::run(format!("{}: {e}", path.display())))?;
        if !value.is_object()
            || value.get("folders").is_some_and(|v| {
                !v.as_array().is_some_and(|folders| {
                    folders.iter().all(|f| {
                        f.get("path")
                            .or_else(|| f.get("uri"))
                            .is_some_and(Value::is_string)
                    })
                })
            })
        {
            return Err(Error::run(format!(
                "{}: 잘못된 작업 공간 또는 folders 목록",
                path.display()
            )));
        }
        Ok((actual, Kind::Workspace))
    }
}

pub struct Registered<'a> {
    occupied: BTreeMap<PathBuf, &'a str>,
    legacy: BTreeMap<PathBuf, &'a str>,
}

impl<'a> Registered<'a> {
    pub fn new(catalog: &'a Catalog) -> Result<Self> {
        let mut occupied = BTreeMap::new();
        let mut legacy = BTreeMap::new();
        for (name, project) in &catalog.projects {
            let nominal = catalog.root.join(catalog::portable_path(&project.path)?);
            for path in [&nominal, catalog.path(name)] {
                occupied.insert(
                    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()),
                    name.as_str(),
                );
            }
            for path in catalog.legacy.get(name).into_iter().flatten() {
                legacy.insert(path.clone(), name.as_str());
            }
        }
        Ok(Self { occupied, legacy })
    }

    pub fn owner(&self, path: &Path, actual: &Path) -> Option<&str> {
        self.occupied
            .get(actual)
            .or_else(|| self.legacy.get(path))
            .copied()
    }
}

fn shell_arg(value: &str) -> String {
    let escaped = if cfg!(windows) {
        value.replace('\'', "''")
    } else {
        value.replace('\'', "'\\''")
    };
    format!("'{escaped}'")
}

struct Candidate {
    path: PathBuf,
    linked: bool,
}
fn candidates(root: &Path, failed: &mut bool) -> Result<Vec<Candidate>> {
    let mut pending = vec![root.to_owned()];
    let mut found = Vec::new();
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(&dir) {
            Err(e) if dir == root => return Err(Error::run(format!("{}: {e}", dir.display()))),
            Err(e) => {
                eprintln!("탐색 오류 {}: {e}", dir.display());
                *failed = true;
                continue;
            }
            Ok(entries) => entries,
        };
        for entry in entries {
            let check = || -> std::io::Result<()> {
                let entry = entry?;
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name == ".git" {
                    found.push(Candidate {
                        path: dir.clone(),
                        linked: false,
                    });
                    return Ok(());
                }
                if name != ".workspaces" && init::ignored(&name) {
                    return Ok(());
                }
                let ty = entry.file_type()?;
                if ty.is_file() {
                    if catalog::workspace_path(&path) {
                        found.push(Candidate {
                            path,
                            linked: false,
                        });
                    }
                } else if init::link(&fs::symlink_metadata(&path)?) {
                    if path.join(".git").try_exists().unwrap_or(false)
                        || catalog::workspace_path(&path)
                    {
                        found.push(Candidate { path, linked: true });
                    }
                } else if ty.is_dir() {
                    pending.push(path);
                }
                Ok(())
            };
            if let Err(e) = check() {
                eprintln!("탐색 오류 {}: {e}", dir.display());
                *failed = true;
            }
        }
    }
    found.sort_by(|a, b| (a.linked, &a.path).cmp(&(b.linked, &b.path)));
    Ok(found)
}

pub fn run(catalog: &Catalog) -> Result<u8> {
    let registered = Registered::new(catalog)?;
    let mut failed = false;
    let mut git = None;
    let mut seen: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    let mut fresh = Vec::new();
    let mut counts = BTreeMap::new();
    for candidate in candidates(&catalog.root, &mut failed)? {
        let path = candidate.path;
        let result = validate(&path, &mut git);
        let (actual, kind) = match result {
            Ok(target) => target,
            Err(e) => {
                eprintln!("탐색 오류 {}: {}", path.display(), e.message);
                failed = true;
                continue;
            }
        };
        if let Some(owner) = registered.owner(&path, &actual) {
            let label = if path == catalog.path(owner) {
                "기등록"
            } else {
                "등록 경로 중복"
            };
            println!("[{label}] {owner}   {}", path.display());
        } else if let Some(first) = seen.get(&actual) {
            println!("[경로 중복] {} → {}", path.display(), first.display());
        } else {
            seen.insert(actual, path.clone());
            let base = basename(&path, kind).unwrap_or("project").to_owned();
            *counts.entry(base.to_lowercase()).or_insert(0usize) += 1;
            fresh.push((path, kind, base));
        }
    }
    let mut used: BTreeSet<_> = counts.keys().cloned().collect();
    if fresh.is_empty() {
        println!("새 후보가 없습니다.");
    }
    for (path, kind, base) in fresh {
        let key = base.to_lowercase();
        let arg = shell_arg(&path.to_string_lossy());
        if catalog.owner(&base).is_some() || counts[&key] > 1 || !catalog::valid_name(&base) {
            let stem = if catalog::valid_name(&base) {
                &base
            } else {
                "project"
            };
            let name = (2..)
                .map(|n| format!("{stem}-{n}"))
                .find(|n| catalog.owner(n).is_none() && used.insert(n.to_lowercase()))
                .unwrap();
            println!(
                "[이름 충돌/변경 필요] {base}   {kind}   dev add {arg} --name {}",
                shell_arg(&name)
            );
        } else {
            println!("[새 후보] {base}   {kind}   dev add {arg}");
        }
    }
    Ok(u8::from(failed))
}
