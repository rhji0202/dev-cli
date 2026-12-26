# 변경 기록

## 4.0.0

`--apply`를 붙여야 적용되던 명령이 모두 바로 실행됩니다. **옵션 없이 미리 보기로 쓰던 스크립트와 습관은 이제 실제로 변경하므로 `--dry-run`을 붙이세요.**

| 명령 | 3.1.0에서 옵션 없이 실행 | 4.0.0에서 옵션 없이 실행 |
|---|---|---|
| `dev clone [이름]` | 복제 계획 표시 | 누락된 저장소 복제 |
| `dev bootstrap` | 설정과 복제 계획 표시 | 장치 설정과 목록 저장, 누락된 저장소 복제 |
| `dev doctor --fix` | 복구 계획 표시 | 개발 루트 생성, 빠진 `remote` 저장, 누락된 저장소 복제 |
| `dev clean <이름>`, `dev clean --all` | 정리할 파일 표시 | 확인된 산출물을 복구 폴더로 이동 |
| `dev clean` | 전체 프로젝트의 정리할 파일 표시 | 변경 없이 거부(종료 코드 2). 이름, `--all`, `--dry-run` 중 하나가 필요 |
| `dev recover`, `dev recover --backup <ID>` | 복구 계획 표시 | 중단된 저장 마무리, 손상된 카탈로그 복원 |
| `dev backup create` | 저장 범위 표시 | 스냅샷 저장 |
| `dev backup restore <ID>` | 복원 계획 표시 | 누락된 설정 파일 복원 |

- 위 명령은 모두 `--dry-run`을 붙이면 변경 없이 계획만 표시합니다. `--fix` 없는 `dev doctor`는 이전처럼 점검만 합니다.
- `--apply`를 붙인 기존 명령은 그대로 동작합니다. 이제 효과가 없는 옵션이라 도움말과 자동 완성에서 숨겼습니다. `--dry-run`과 함께 쓰면 이전처럼 인자 오류입니다.
- 기존 저장소와 설정 보존, 실행 중인 서버 확인, 백업 충돌 확인 같은 안전 검사는 그대로입니다.
- `dev clean`, `dev recover`, `dev backup create`, `dev backup restore`가 실제로 한 일을 표시하고, 미리 보기에는 `[dry-run]`을 붙입니다.
- `dev bootstrap`이 새 장치에서 쓸 수 없는 개발 루트를 설정 저장 전에 거부합니다. 이전에는 `--apply`에서 잘못된 루트가 `local.toml`에 저장되어 `--root`를 고쳐 다시 실행해도 무시됐습니다.
- `dev recover --backup <ID>`가 스냅샷을 먼저 검증합니다. 잘못된 ID면 중단된 저장도 건드리지 않습니다.

## 3.1.0

- `dev ps`가 서버가 모두 멈춘 프로젝트를 숨기고 개수만 알려 줍니다. 실행 중, 실패, 상태 불명처럼 살펴볼 서버가 하나라도 있으면 그 프로젝트의 서버를 모두 표시합니다. 이전처럼 전체를 보려면 `dev ps --all`을 쓰세요. `dev ps` 출력에서 멈춘 프로젝트를 찾던 스크립트도 `--all`이 필요합니다.
- `dev ps`가 터미널에서 이름 길이와 한글 폭에 맞춰 열을 정렬합니다. 파이프나 파일로 보낼 때는 이전과 같은 탭 구분입니다.
- 서버 로그가 실행 중에도 파일당 약 10 MB를 넘지 않습니다. 현재 파일과 직전 파일 하나만 남기며 `dev logs`의 `--tail`과 `--follow`는 두 파일을 이어서 보여 줍니다. 이전에는 로그가 계속 커졌습니다. 이전 버전으로 시작한 서버에는 다시 시작할 때부터 적용되고, 그때 이미 큰 로그는 마지막 10 MB만 남깁니다.
- 실행할 때마다 로그에 시작 시각이 있는 구분선을 넣습니다.
- 환경 변수가 없는 서버의 출력도 줄 단위로 기록합니다. 줄바꿈 없이 출력한 내용은 다음 줄바꿈이나 서버가 스스로 종료할 때 로그에 나타납니다.

## 3.0.0

서버 관리와 새 PC 복원에 집중하기 위해 Git, GitHub CLI, Orca와 겹치는 명령을 제거했습니다. 제거한 명령을 입력하면 아무것도 실행하지 않고 인자 오류(종료 코드 2)로 끝납니다. 나머지 명령의 동작과 설정 파일, 서버 기록, 백업 형식은 2.4.0과 같습니다.

| 제거한 명령 | 대신 쓸 명령 |
|---|---|
| `dev status`, `dev git status` | 전체는 `dev dashboard --once`, 저장소 하나는 `git status -sb` |
| `dev git sync` | `git pull --ff-only` |
| `dev branch list`, `create`, `switch`, `delete` | `git branch -vv`, `git branch <이름>`, `git switch <이름>`, `git branch -d <이름>` |
| `dev worktree list`, `add`, `remove` | `git worktree list`, `git worktree add <폴더> <브랜치>`, `git worktree remove <폴더>` |
| `dev github`(`gh`) `doctor`, `repo` | `gh auth status`, `gh repo view` |
| `dev github prs`, `pr`, `checks`, `issues` | `gh pr list`, `gh pr view <번호>`, `gh pr checks <번호>`, `gh issue list` |
| `dev orca doctor`, `status` | `orca status`, `orca repo list` |
| `dev orca workspaces`, `activate` | `orca worktree list`, `orca worktree activate --worktree <선택자>` |

`git`과 `gh` 명령은 해당 저장소 폴더에서 실행하세요. 폴더는 `dev list`에서 확인할 수 있습니다. 제거한 명령과 달리 변경 명령은 `--apply` 없이 바로 실행됩니다.

## 2.4.0

- 저장소 폴더나 그 하위 폴더에서 `dev up`, `dev down`, `dev restart`, `dev logs`의 이름을 생략하면 현재 폴더의 등록 프로젝트를 쓰고 그 이름을 표시합니다. 등록 경로가 겹치면 가장 안쪽 프로젝트를 고릅니다. 등록되지 않은 폴더이거나 하나로 정할 수 없으면 실행하지 않습니다. 이전에는 이름이 없으면 인자 오류였으므로, 이름을 변수로 넘기는 스크립트는 빈 값이 전달되지 않는지 확인하세요.
- `dev logs <프로젝트>`가 추가 서버를 쓰는 프로젝트에서 파일 오류 대신 로그를 볼 수 있는 서버 이름을 알려 줍니다.
- `dev branch create`가 변경하거나 추적하지 않은 파일이 있어도 브랜치를 만듭니다. 현재 커밋에 브랜치만 추가하고 작업 파일과 인덱스는 바꾸지 않습니다. merge나 rebase 진행 중이면 이전처럼 거부합니다.

## 2.3.1

- `dev ps`, 대시보드, `dev workspace status`, `dev remove`가 compose 서비스의 상태를 시작할 때와 같은 환경 변수로 조회합니다. 이전에는 `dev env`에 저장한 필수 변수가 있으면 `unknown`으로 표시되고, `COMPOSE_PROJECT_NAME`을 저장하면 다른 compose 프로젝트의 상태를 봤습니다. 이런 서비스가 실행 중이면 `dev remove`가 거부합니다.
- compose 명령의 오류와 상태 진단에서 `dev env`에 저장한 값을 가립니다.

## 2.3.0

- `dev add`와 `dev init`이 저장소의 origin을 HTTPS 주소로 바꿔 `remote`에 저장하므로, 등록 목록만으로 새 PC에서 `dev bootstrap`과 `dev clone`으로 복원할 수 있습니다. 주소에 포함된 사용자 이름과 토큰은 저장하지 않습니다. 지원하지 않는 주소면 등록만 하고 알립니다. 이전에는 주소를 저장하지 않아 복제를 건너뛰었습니다.
- `dev doctor --fix`가 이미 등록한 저장소의 빠진 `remote`를 찾아 보여 주고 `--apply`로 저장합니다. 이미 있는 `remote`는 바꾸지 않습니다.
- `dev clone`, `dev bootstrap`, `dev doctor --fix`가 `--apply`로 HTTPS 복제할 때 사용자의 Git 인증 도우미를 사용해 비공개 저장소도 복제합니다. 시스템·전역 Git 설정에서 `credential` 설정만 읽으며, 등록 목록에 적힌 호스트로 그 호스트용 인증이 전송됩니다. 훅, 템플릿, URL 재작성, HTTP 리디렉션, 터미널 암호 입력은 계속 사용하지 않습니다. 복제에 실패하면 인증, 접근 권한, 네트워크 중 원인과 다음 행동을 알립니다.
- `dev git sync --apply`, `dev branch switch --apply`, `dev worktree add --apply`처럼 저장소를 바꾸는 Git 명령을 60초에 강제 종료하지 않습니다. 이전에는 체크아웃이 오래 걸리면 파일 일부만 갱신되고 `index.lock`이 남았습니다. 조회(60초)와 fetch(120초)의 제한은 그대로입니다.
- `dev workspace up|restart <그룹>`이 그룹에 있는 프로젝트를 `dev up <프로젝트>`와 같은 서버로 시작합니다. 이전에는 추가 서버 대신 루트 `scripts.dev`를 실행했습니다. 프로젝트의 compose 서비스도 함께 시작하며, 그룹의 `down`은 compose 서비스를 종료하지 않습니다.
- 프로젝트에 설정한 환경 변수를 추가 서버와 compose 명령에도 전달합니다. 같은 이름을 서버에 직접 설정하면 그 값이 우선합니다. 이전에는 `dev env set <프로젝트>`가 성공해도 추가 서버에 적용되지 않았습니다.
- `dev add`가 추가 서버와 겹치는 이름과 별칭을 거부합니다. 이전에는 등록된 뒤 그 추가 서버를 쓸 수 없었습니다.
- 여러 줄 환경 변수 값(PEM 키 등)도 로그에서 줄마다 가립니다. 이전에는 전체가 `server.log`에 저장됐습니다. 이미 저장된 로그는 바뀌지 않으므로 필요하면 로그를 지우고 키를 교체하세요.
- `dev env set`이 표준입력 맨 앞의 BOM을 제거합니다. Windows PowerShell 5.1에서 파이프로 넣은 값 앞에 보이지 않는 문자가 저장될 수 있었습니다.
- `dev remove`가 프로젝트와 추가 서버의 실행 설정, 환경 변수, 실행 기록과 로그를 함께 삭제하고, 삭제하는 항목의 이름을 결과와 `--dry-run`에 표시합니다. 서버가 실행 중이면 이름을 알리고 거부합니다. 이전에는 비밀값이 남고 `dev env`로 지울 수 없었습니다.
- 도움말과 인자 오류의 사용법에 `app-<해시>.exe` 대신 `dev`를 표시하고, 비어 있던 명령·인자·옵션 설명을 채웠습니다.

## 2.2.0

- 추가 서버가 있는 프로젝트는 `servers.toml`에 자체 서버를 명시했을 때만 `dev up <프로젝트>`와 `dev restart <프로젝트>`가 그 서버를 함께 실행합니다. 이전에는 자동 감지한 루트 `scripts.dev`도 실행해 추가 서버와 포트가 겹칠 수 있었고, 자체 실행 설정이 없으면 `건너뜀` 메시지가 나왔습니다. 루트 `scripts.dev`도 함께 실행하려면 `dev config <프로젝트> set`으로 지정하세요.
- 이런 프로젝트의 상태를 추가 서버를 종합해 표시합니다. 모두 실행 중이면 `running`, 일부만 실행 중이면 `partial`입니다. 이전에는 추가 서버가 모두 실행 중이어도 `stopped`였습니다. `dev ps`, 대시보드, `dev workspace status`에 적용됩니다.
- `servers.toml`의 자체 서버 키가 프로젝트의 정식 이름과 대소문자만 다르면 `dev up <프로젝트>`가 건너뛰지 않고 오류로 알립니다.

## 2.1.0

- docker compose 서비스를 서버로 등록합니다. `dev config <서버> set --project <프로젝트> --compose <서비스>`로 등록하면 `dev up`은 `docker compose up -d --wait`, `dev down`은 `docker compose stop`을 실행하고, `dev logs`와 `dev ps`도 `docker compose`로 로그와 상태를 보여 줍니다. compose 서비스는 `dev workspace` 그룹에 넣을 수 없습니다.
- 추가 서버가 있는 프로젝트는 `dev up <프로젝트>`가 그 프로젝트의 서버를 모두 시작합니다. compose 서비스, 프로젝트 자체 서버, 추가 서버 순서로 시작하고 `dev down`은 반대 순서로 종료하며 `dev restart`도 전체에 적용됩니다. 이미 실행 중인 서버는 그대로 두고, 자체 실행 설정이 없는 프로젝트는 건너뜁니다. 이전에는 프로젝트 자체 서버만 다뤘습니다.
- `dev ps`가 추가 서버를 소속 프로젝트 아래에 들여 써서 표시합니다.

## 2.0.2

- macOS에서 `setsid`·`setpgid`로 프로세스 그룹을 벗어난 하위 프로세스도 서버의 일부로 다룹니다. 이런 프로세스가 연 포트를 서버 소유로 인식하고, `dev down`이 함께 종료합니다. 이전에는 기동 확인이 실패하거나 `dev down` 뒤에도 포트가 남았습니다. 부모가 먼저 종료된 하위 프로세스는 여전히 정리되지 않습니다.

## 2.0.1

- Windows에서 종료할 때 하위 프로세스를 함께 끝내는 셸(에이전트·IDE·CI 등)에서 `dev up`을 실행해도, 셸이 끝난 뒤 개발 서버가 계속 실행됩니다. 이전에는 서버가 함께 종료되고 `dev ps`에 stale로 남았습니다.
- `dev branch delete`가 detached HEAD 상태에서는 삭제를 거부합니다. 이전에는 브랜치에만 있던 커밋의 유일한 참조가 지워질 수 있었습니다.

## 2.0.0

- 최상위 `dev sync` 명령(`export`, `import`)을 제거했습니다. 새 PC로 옮길 때는 `projects.toml`을 복사해 `dev bootstrap --from <파일>`을 사용합니다. 이전에 내보낸 파일과 기존 설정 파일은 그대로 읽습니다. `dev git sync`는 유지됩니다.

## 1.2.0

- 한 저장소(모노레포)의 하위 앱을 이름 있는 서버로 추가합니다. `dev config <서버> set --project <프로젝트> … --cwd <하위 폴더>`로 등록하고 `dev up`, `down`, `restart`, `logs`, `env`, `workspace`에서 프로젝트처럼 씁니다. 프로젝트당 여러 서버를 둘 수 있으며 `dev ps`와 대시보드에 표시됩니다.
- 서버별 기동 대기 시간 `startup_timeout`(`--startup-timeout`, 1~3600초, 기본 20초)을 지정합니다.
- 장치 환경 변수가 있는 서버의 출력도 로그에 저장합니다. 8바이트 이상인 환경 변수 값은 줄 단위로 `********`로 가린 뒤 기록합니다.

## 1.1.0

- 공개 저장소 기준으로 배포합니다. `irm …/install.ps1 | iex`(Windows)와 `curl -fsSL …/install.sh | sh`(macOS) 한 줄로 GitHub 계정이나 `gh` 없이 설치합니다. 스크립트는 사용자 폴더에 설치하고 사용자 PATH에 한 번만 추가합니다. 기존 설치는 덮어쓰지 않고 `dev update apply`를 실행합니다.
- `dev-install --release <폴더>`가 내장 Ed25519 공개 키로 `SHA256SUMS.sig`와 ZIP 체크섬을 검증한 뒤에만 설치합니다. 설치 검증에 Python이 필요하지 않습니다.
- 새로 설치하면 자동 업데이트가 켜져 있습니다(`dev update auto off`로 끄기). 첫 자동 확인은 설치 24시간 뒤이며 기존 설치의 설정은 바꾸지 않습니다.
- 업데이트 확인과 다운로드는 `gh` 대신 운영체제의 `curl`로 공개 Releases에서 HTTPS로 받습니다. 서명·체크섬 검사는 그대로입니다.
- 릴리스 워크플로는 저장소 ID만 확인하고 공개 저장소에서도 서명합니다. 서명 작업은 `v1.*` 태그 푸시에서만 실행됩니다.

## 1.0.0

- Windows x64, macOS Apple Silicon·Intel의 네이티브 빌드와 서명된 배포 피드를 제공합니다.
- 설치판의 `dev update`, `apply`, `rollback`, `auto on|off`로 버전을 관리합니다. 자동 갱신은 사용자가 활성화하면 다음 일반 명령부터 하루 한 번 백그라운드로 동작합니다.
- 설치기는 Ed25519 서명, SHA-256, 크기, 실행 파일 헤더와 실제 버전을 검사합니다. 새 버전 검증을 끝낸 뒤 활성 파일을 원자적으로 전환합니다.
- 비공개 릴리스 자산은 ZIP, 플랫폼별 실행 파일·서명된 매니페스트, SHA256SUMS 및 서명을 포함합니다.

## 0.9.0

- `status`는 최대 네 저장소를 동시에 조회하고 등록 순서로 출력합니다. Git 루트와 외부 필터 설정을 함께 점검합니다. Windows에서는 외부 프로세스 종료 핸들을 기다립니다.
- 로컬 Git 조회·변경에는 60초, fetch에는 120초 제한을 적용합니다. 자격 증명을 포함할 수 있는 표준 오류는 표시하지 않습니다.
- 설정 경로의 링크를 확인하고 Windows에서 장치 설정·백업 파일을 쓰기 전에 소유자 및 SYSTEM 전용 ACL을 설정합니다. 장치 환경 변수를 전달하는 서버의 출력은 로그에 기록하지 않습니다.
- `dev recover --apply`가 중단된 두 파일 쓰기를 복구합니다. `dev recover --backup <ID> --apply`는 서식이 손상된 카탈로그 파일을 검증된 스냅샷으로 복원하고 손상 원문과 유효한 설정을 보존합니다.
- `python scripts/bench_status.py <기존 실행파일> <새 실행파일>`로 하나의 임시 카탈로그에서 모의 gh 프로세스, 단일 저장소, 16개 저장소를 각각 한 번 예열하고 다섯 번 측정합니다.

Windows x64, Git 2.51.2, Rust 1.98.1, 릴리스 빌드의 중앙값(ms)은 모의 gh 50.7 → 41.9, 단일 저장소 241.3 → 257.5, 16개 저장소 2808 → 1694였습니다. 단일 조회에는 외부 필터 차단을 위한 설정 검사가 추가됐습니다.
