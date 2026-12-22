use super::{overview, plan};
use crate::{
    Result,
    catalog::{self, Catalog, Kind},
    cli, platform, status,
};

const PAGE: usize = 5;

pub fn run(once: bool) -> Result<()> {
    let interactive = !once && cli::interactive();
    let dir = catalog::config_dir()?;
    let mut page: usize = 0;
    loop {
        let catalog = Catalog::load()?;
        let states = overview(&catalog, false);
        let named = plan::named(&catalog, &dir).unwrap_or_default();
        let server = |name: &str| {
            let row = states
                .as_ref()
                .ok()
                .and_then(|s| s.get(name))
                .cloned()
                .unwrap_or_default();
            let (phase, ports) = if states.is_ok() {
                (row.phase, row.ports)
            } else {
                ("unknown", "?".into())
            };
            let settings = match plan::resolve(&catalog, name, &dir) {
                Ok(p) => format!(
                    "{}{}",
                    match (&p.compose, p.auto) {
                        (Some(service), _) => format!("compose {service}"),
                        (None, true) => "자동 감지".into(),
                        (None, false) => "servers.toml".into(),
                    },
                    p.port
                        .map_or_else(String::new, |port| format!(" · 예상 TCP {port}"))
                ),
                Err(_)
                    if named.iter().any(|(_, p)| p == name)
                        && plan::unconfigured(&catalog, &dir, name).unwrap_or_default() =>
                {
                    "추가 서버만 실행".into()
                }
                Err(_) => format!("설정 필요 · dev config {name:?}"),
            };
            format!("{phase}   TCP {ports}   {settings}")
        };
        let pages = catalog.projects.len().div_ceil(PAGE).max(1);
        page = page.min(pages - 1);
        if interactive {
            print!("\x1b[2J\x1b[H");
        }
        println!("개발 대시보드   프로젝트 {}개", catalog.projects.len());
        if let Err(e) = &states {
            println!("서버 상태 조회 실패: {}", e.message);
        }
        let mut git = None;
        for (name, project) in catalog
            .projects
            .iter()
            .skip(page * PAGE)
            .take(if interactive { PAGE } else { usize::MAX })
        {
            let path = catalog.path(name);
            let git_status = match project.kind {
                Kind::Workspace => "VS Code 작업 공간".into(),
                Kind::Repo => match git.get_or_insert_with(|| platform::find_tool("git")) {
                    Ok(program) => status::inspect(program, path)
                        .unwrap_or_else(|e| format!("조회 실패 · {e}")),
                    Err(e) => e.clone(),
                },
            };
            println!("\n{name}   {}\n  {git_status}", server(name));
            for (extra, _) in named.iter().filter(|(_, p)| p == name) {
                println!("  서버 {extra}   {}", server(extra));
            }
        }
        if !interactive {
            return Ok(());
        }
        println!(
            "\n페이지 {}/{}   n 다음 · p 이전 · r 새로고침 · q 종료 (Enter로 선택)",
            page + 1,
            pages
        );
        match cli::prompt(">")?.to_ascii_lowercase().as_str() {
            "q" => return Ok(()),
            "n" => page = (page + 1).min(pages - 1),
            "p" => page = page.saturating_sub(1),
            _ => (),
        }
    }
}
