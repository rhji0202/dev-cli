use crate::{Error, Result, catalog::config_dir, cli::Env, safe_fs::error, storage};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, IsTerminal, Read},
    path::Path,
};

pub const FILE: &str = "env.toml";
pub type Variables = BTreeMap<String, String>;
type Projects = BTreeMap<String, Variables>;

fn valid_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    bytes
        .next()
        .is_some_and(|b| b == b'_' || b.is_ascii_alphabetic())
        && bytes.all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

fn read(dir: &Path) -> Result<Projects> {
    let text = storage::device_text(dir, FILE)?.unwrap_or_default();
    let projects: Projects = toml::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::config("env.toml 형식을 확인하세요."))?;
    for vars in projects.values() {
        let mut names = BTreeSet::new();
        if vars.iter().any(|(k, v)| {
            !valid_key(k) || !names.insert(k.to_ascii_uppercase()) || v.contains('\0')
        }) {
            return Err(Error::config(
                "env.toml에 잘못된 키, 중복 키 또는 값이 있습니다.",
            ));
        }
    }
    Ok(projects)
}

pub fn variables(dir: &Path, name: &str) -> Result<Variables> {
    Ok(read(dir)?.remove(name).unwrap_or_default())
}

/// env.toml without the tables of these servers: removed names with their keys, and the text
/// before and after.
pub fn without(dir: &Path, names: &[String]) -> Result<Option<(Vec<String>, String, String)>> {
    let Some(original) = storage::device_text(dir, FILE)? else {
        return Ok(None);
    };
    let mut removed = Vec::new();
    let mut projects = read(dir)?;
    projects.retain(|name, vars| {
        let keep = !names
            .iter()
            .any(|n| n.to_lowercase() == name.to_lowercase());
        if !keep {
            let keys: Vec<_> = vars.keys().map(String::as_str).collect();
            removed.push(format!("{name} ({})", keys.join(", ")));
        }
        keep
    });
    if removed.is_empty() {
        return Ok(None);
    }
    let text = toml::to_string(&projects).map_err(|_| Error::run("환경 변수 저장 형식 오류"))?;
    Ok(Some((removed, original, text)))
}

fn input(pipe: bool) -> Result<String> {
    let value = if io::stdin().is_terminal() {
        if pipe {
            return Err(Error::config(
                "--stdin에는 파이프 또는 입력 리디렉션이 필요합니다.",
            ));
        }
        rpassword::prompt_password("값 (숨김 입력): ").map_err(error)?
    } else {
        let mut value = String::new();
        io::stdin()
            .read_to_string(&mut value)
            .map_err(|_| Error::run("UTF-8 표준입력을 읽을 수 없습니다."))?;
        if value.ends_with('\n') {
            value.pop();
            if value.ends_with('\r') {
                value.pop();
            }
        }
        // Windows PowerShell can put byte order marks before the piped text.
        value.trim_start_matches('\u{feff}').to_owned()
    };
    if value.contains('\0') {
        return Err(Error::config("환경 변수 값에는 NUL을 사용할 수 없습니다."));
    }
    Ok(value)
}

pub fn run(command: Env) -> Result<()> {
    let dir = config_dir()?;
    let (name, key, dry, source) = match command {
        Env::List { name } => {
            let catalog = crate::catalog::Catalog::load()?;
            let key = crate::server::find(&catalog, &dir, &name)?;
            let vars = variables(&dir, &key)?;
            println!("{key}: 환경 변수 {}개", vars.len());
            for k in vars.keys() {
                println!("{k}=********");
            }
            if let Some((project, vars)) = crate::server::inherited(&catalog, &dir, &key)? {
                for k in vars.keys() {
                    println!("{k}=******** (프로젝트 {project})");
                }
            }
            return Ok(());
        }
        Env::Set {
            name,
            key,
            stdin,
            dry_run,
        } => (name, key, dry_run, Some(stdin)),
        Env::Remove { name, key, dry_run } => (name, key, dry_run, None),
    };
    if !valid_key(&key) {
        return Err(Error::config(
            "키는 영문자 또는 _로 시작하고 영숫자와 _만 사용할 수 있습니다.",
        ));
    }
    // A person at a password prompt must not hold a configuration writer lock.
    let value = source.filter(|_| !dry).map(input).transpose()?;
    let (catalog, _lock) = storage::device_catalog(&dir, !dry)?;
    let name = crate::server::find(&catalog, &dir, &name)?;
    let mut projects = read(&dir)?;
    let vars = projects.entry(name.clone()).or_default();
    if vars
        .keys()
        .any(|k| k != &key && k.eq_ignore_ascii_case(&key))
    {
        return Err(Error::config("기존 키의 대소문자 표기를 사용하세요."));
    }
    let action = if source.is_some() {
        if let Some(value) = value {
            vars.insert(key.clone(), value);
        }
        "설정"
    } else {
        if vars.remove(&key).is_none() {
            return Err(Error::config("등록된 환경 변수 키가 아닙니다."));
        }
        if vars.is_empty() {
            projects.remove(&name);
        }
        "삭제"
    };
    if !dry {
        let text =
            toml::to_string(&projects).map_err(|_| Error::run("환경 변수 저장 형식 오류"))?;
        storage::save_device(&dir, FILE, &text)?;
    }
    println!(
        "{}{}: {} {}",
        if dry { "[dry-run] " } else { "" },
        name,
        key,
        action
    );
    Ok(())
}
