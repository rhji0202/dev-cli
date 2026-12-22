// Server settings, variables and records that leave together with a project.
use super::{Target, compose, control, plan, runtime_io};
use crate::{Error, Result, catalog::Catalog, environment, safe_fs, storage};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

pub struct Removal {
    /// File name with its text before and after.
    files: Vec<(&'static str, String, String)>,
    records: Vec<PathBuf>,
    details: Vec<String>,
    // No server can start between the running check and the catalog change.
    _control: Option<File>,
}

/// Plans the cleanup, or refuses with the names of servers that still run.
pub fn removal(catalog: &Catalog, dir: &Path, project: &str, dry: bool) -> Result<Removal> {
    let runtime = dir.join("runtime");
    let control = match safe_fs::inspect(&runtime)? {
        Some(_) => control(&runtime, dry)?,
        None => None,
    };
    let servers = plan::without_project(catalog, dir, project)?;
    let mut running = Vec::new();
    let mut details = Vec::new();
    let mut records = Vec::new();
    let mut recorded = Vec::new();
    for name in &servers.names {
        let target = Target::new(&runtime, name);
        if target.held()? || target.check_orphan().is_err() {
            running.push(name.clone());
        }
        if safe_fs::inspect(&target.dir)?.is_some() {
            records.push(target.dir);
            recorded.push(name.as_str());
        }
    }
    let composed = plan::compose_servers(dir)?
        .into_iter()
        .filter(|name| servers.names.contains(name))
        .map(|name| {
            let plan = plan::resolve(catalog, &name, dir);
            (name, plan)
        })
        .collect();
    for (name, row) in compose::status(composed) {
        match row.phase {
            "running" | "starting" => running.push(name),
            // Docker may be off or the project folder gone. Neither should block the removal.
            "unknown" => details.push(format!(
                "확인하지 못한 compose 서비스: {name} ({})",
                row.detail
            )),
            _ => (),
        }
    }
    if !running.is_empty() {
        running.sort();
        return Err(Error::run(format!(
            "실행 중인 서버가 있어 등록을 해제하지 않았습니다: {}. 먼저 종료하세요: dev down {project}",
            running.join(", ")
        )));
    }

    let mut files = Vec::new();
    if let Some((before, after)) = servers.text {
        details.push(format!(
            "함께 삭제 · 서버 설정: {}",
            servers.keys.join(", ")
        ));
        files.push((plan::FILE, before, after));
    }
    if let Some((removed, before, after)) = environment::without(dir, &servers.names)? {
        details.push(format!("함께 삭제 · 환경 변수: {}", removed.join(", ")));
        files.push((environment::FILE, before, after));
    }
    if !recorded.is_empty() {
        details.push(format!(
            "함께 삭제 · 실행 기록과 로그: {}",
            recorded.join(", ")
        ));
    }
    Ok(Removal {
        files,
        records,
        details,
        _control: control,
    })
}

impl Removal {
    /// Names of everything that is deleted, without any values.
    pub fn details(&self) -> &[String] {
        &self.details
    }

    /// Settings go first, so an interrupted removal can be repeated while the project is still
    /// registered. They come back if the catalog cannot be changed.
    pub fn apply(self, dir: &Path, commit: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut saved = Vec::new();
        let result = self
            .files
            .iter()
            .try_for_each(|(file, before, after)| {
                storage::save_device(dir, file, after)?;
                saved.push((file, before));
                Ok(())
            })
            .and_then(|()| commit());
        if let Err(mut error) = result {
            for (file, before) in saved {
                if let Err(e) = storage::save_device(dir, file, before) {
                    error.message += &format!("\n{file} 되돌리기 실패: {}", e.message);
                }
            }
            return Err(error);
        }
        for record in self.records {
            runtime_io(|| fs::remove_dir_all(&record)).map_err(|e| {
                Error::run(format!(
                    "등록은 해제했지만 실행 기록을 지우지 못했습니다. 직접 삭제하세요: {} ({e})",
                    record.display()
                ))
            })?;
        }
        Ok(())
    }
}
