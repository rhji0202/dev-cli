# dev-cli 1.1.0

Windows와 macOS에서 Git 저장소와 VS Code 작업 공간을 이름으로 엽니다. 기존 PC에서 목록과 복제 주소를 준비하고 새 PC에서 누락된 저장소를 복원할 수 있습니다. 패키지 이름은 `dev-cli`, 실행 명령은 `dev`입니다.

## 설치

**Windows · PowerShell**

```powershell
irm https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.ps1 | iex
```

**macOS · 터미널**

```sh
curl -fsSL https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.sh | sh
```

GitHub 계정이나 `gh` 없이 공개 Releases의 최신 정식 버전을 받아 서명을 검증한 뒤 사용자 폴더(Windows `%LOCALAPPDATA%\dev-cli`, macOS `~/dev-cli`)에 설치하고 사용자 PATH에 추가합니다. 관리자 권한은 필요 없습니다. 이미 설치돼 있으면 덮어쓰지 않고 `dev update apply`를 실행합니다. 설치 폴더와 설정 폴더는 독립적이며 기존 카탈로그를 계속 사용합니다. 자동 업데이트는 켜진 상태로 설치되며 `dev update auto off`로 끌 수 있습니다. 수동 설치, 서명 검증 순서, 업데이트와 이전 버전 복구 명령은 [설치 안내](release/INSTALL.md)에 있습니다. [변경 기록](CHANGELOG.md)에는 성능 측정 조건과 버전별 변경점이 있습니다.

## 소스 빌드와 첫 실행

Rust stable과 Cargo, Git을 준비하세요. Windows MSVC 환경은 Visual Studio Build Tools의 C++ 빌드 도구, macOS는 Xcode Command Line Tools가 필요합니다. 저장소에서 아래 명령을 실행하면 바로 사용할 수 있습니다.

**Windows · PowerShell**

```powershell
cargo build --release --locked
.\target\release\dev.exe init
.\target\release\dev.exe list
.\target\release\dev.exe doctor
```

**macOS · 터미널**

```sh
cargo build --release --locked
./target/release/dev init
./target/release/dev list
./target/release/dev doctor
```

어느 디렉터리에서나 `dev`로 호출하려면 저장소에서 `cargo install --path . --locked --bin dev`를 실행하세요. Cargo의 사용자 바이너리 폴더가 PATH에 있어야 합니다. 이후 예시의 `dev`는 위 릴리스 파일 경로로도 실행할 수 있습니다.

## GitHub 조회

프로젝트 이름 또는 별칭을 지정하면 해당 프로젝트의 로컬 Git 설정에서 origin을 읽습니다. 어디에서 실행하든 같은 저장소를 조회합니다. PATH에 Git과 GitHub CLI(`gh`)가 필요합니다. 먼저 `dev gh doctor`로 github.com 활성 계정 인증을 확인하세요.

```sh
dev github repo widget       # 저장소 이름, 공개 범위, 기본 브랜치
dev gh prs wg                 # 열린 PR 번호와 제목 (최대 100개)
dev gh pr wg 31               # 31번 PR의 상태, 초안 여부, 대상·소스 브랜치
dev gh checks wg 31 --json    # 31번 PR의 검사별 상태
dev gh issues dm              # 열린 이슈 번호와 제목 (최대 100개)
```

origin은 자격 증명 없는 `https://github.com/OWNER/REPO.git`, `git@github.com:OWNER/REPO.git`, `ssh://git@github.com/OWNER/REPO.git` 형식을 지원합니다. 로컬 설정의 origin URL 하나만 사용하며 Git 설정 include나 URL 재작성은 적용하지 않습니다. GitHub Enterprise 호스트, 사용자 정보가 든 HTTPS URL, 포트·쿼리가 붙은 URL과 복수 origin은 조회 대상에서 제외합니다. 모든 GitHub 조회는 읽기 전용입니다.

| JSON 상태 | 의미와 확인 방법 |
| --- | --- |
| `origin_missing`, `unsupported_origin` | 로컬 저장소/origin이 없거나 지원 형식에 맞지 않습니다. 프로젝트 경로와 Git 설정을 확인하세요. |
| `unauthenticated` | GitHub 인증이 필요합니다. `gh auth status --hostname github.com`으로 확인하세요. |
| `inaccessible` | 저장소 경로 또는 계정 권한을 확인하세요. GitHub가 비공개 저장소를 404로 응답하면 삭제 여부와 권한 부족을 구분할 수 없습니다. |
| `empty`, `pr_not_found` | 목록이나 보고된 검사가 비어 있거나, 지정한 PR 번호를 찾을 수 없습니다. |
| `ci_pending`, `ci_failed`, `ci_complete` | 대기·진행 중, 실패·취소, 통과·건너뜀입니다. 실패와 대기가 함께 있으면 실패를 우선합니다. |

## Orca 등록과 작업 공간

PATH에 Orca CLI가 있고 로컬 Orca가 실행 중이어야 합니다. `dev orca doctor`는 로컬 런타임에서 등록 목록을 읽을 수 있는지 확인합니다.

```sh
dev orca status wg            # 등록 ID, 경로, 숨김 여부
dev orca workspaces dm --json # 연결된 로컬 작업 공간 ID, 경로, 브랜치
dev orca activate dm main     # main 작업 공간의 활성화 미리보기
```

먼저 `status`와 `workspaces`로 대상을 확인하세요. 예를 들어 현재 경로가 `C:\Example\work\widget\widget`이면 같은 이름의 숨겨진 `C:\Example\archive\widget`가 있어도 현재 경로의 표시 중인 등록을 선택합니다. 실제 경로가 일치하는 표시 중인 등록이 하나로 정해지지 않으면 후보의 ID, 경로와 숨김 여부를 보여줍니다. 작업 공간의 브랜치가 겹치면 전체 ID를 사용하세요. 공백이 든 ID나 경로는 따옴표로 감쌉니다.

```sh
dev orca workspaces wg --repo-id "<후보 등록 ID>"
dev orca activate wg "<작업 공간 ID>" --repo-id "<후보 등록 ID>"
dev orca activate wg "<작업 공간 ID>" --repo-id "<후보 등록 ID>" --apply
```

`--apply`를 붙인 마지막 명령만 Orca로 활성화 요청을 보냅니다. `requested`는 Orca가 요청을 접수했다는 뜻이며, 화면 전환 여부는 Orca에서 확인하세요. 폴더형 작업 공간은 Orca 사이드바에서 여세요. 목록은 선택한 등록의 로컬 작업 공간 최대 1,000개까지 조회합니다. 런타임이 일부 결과만 반환하면 `partial`로 표시하고 활성화를 중단합니다. 터미널 내용, 대화, 프롬프트, 메모는 표시하거나 저장하지 않습니다.

두 연동 모두 하위 명령에 `--json`을 붙이면 `schema_version`, `status`, 한국어 `message`와 `data`를 반환합니다. 종료 코드 0은 정상 조회(빈 목록·CI 진행·미리보기 포함), 1은 조회 오류 또는 CI 실패, 2는 인자·선택·설정 오류입니다. CLI 미설치는 `cli_missing`, 외부 CLI 호출당 10초 초과는 `timeout`입니다. 인증 토큰이나 인증 URL을 입력할 옵션은 없으며 원시 CLI 출력은 전달하지 않습니다. 일반 `dev list`, `status`, `doctor`, 대시보드는 이 연동 조회를 자동 실행하지 않습니다. 기존 자동완성 설치 방법으로 새 PowerShell·Zsh 명령 트리를 다시 생성할 수 있습니다.

## 용량 확인과 정리

`dev disk`는 등록한 프로젝트를 큰 순서로 표시합니다. 합계는 일반 파일의 논리적 바이트 수입니다. 하드 링크와 겹치는 등록 경로는 한 번만 세고, 작업 공간은 `.code-workspace` 파일 자체만 셉니다. 링크·정션, 중첩 저장소, 누락 또는 접근 오류가 있는 경로는 이유와 함께 부분 집계로 표시합니다. 대화형 터미널에서는 긴 집계의 진행 상황을 표준 오류에 표시합니다. 정리 규칙에 해당하지 않는 파일은 종류와 사유별 개수·바이트로 묶어 표시하며 실제 이동 후보는 개별 경로로 표시합니다. 링크가 많을 때 터미널 출력에는 세 경로와 전체 개수를 표시하고, `disk --json`에는 건너뛴 링크를 모두 기록합니다. 폴더별 분류에는 Git 메타데이터와 확인되지 않은 빌드·캐시 폴더도 포함됩니다. **정리 가능**은 그중 생성 근거와 보호 조건을 통과한 파일 크기입니다.

```sh
dev disk
dev disk wg --json
dev clean wg
dev clean wg --dry-run --dependencies
dev clean wg --apply
dev clean --all --apply
```

`clean`은 기본적으로 경로, 근거, 예상 바이트와 건너뛴 이유를 보여 줍니다. 적용하면 프로젝트 안의 새 `.dev-clean-recovery-*` 폴더에 원래 상대 경로를 유지해 파일을 옮깁니다. **이동 직후 디스크 여유 공간은 늘지 않습니다.** 되돌릴 때는 출력된 원래 경로가 비어 있는지 확인한 뒤 옮기세요. 공간을 확보하려면 빌드와 실행을 확인한 뒤 해당 복구 폴더를 직접 비우세요.

- 기본 후보는 Cargo 매니페스트·캐시 서명·파일 헤더가 맞는 `target/{debug,release}/deps/lib이름-해시.rlib`, 대응하는 Python 소스와 바이트코드 헤더가 있는 `__pycache__/*.cpython-버전.pyc`입니다. `dist`, `build`, `.next`라는 이름만으로는 처리하지 않습니다.
- `--dependencies`를 추가하면 `.venv/pyvenv.cfg`가 있는 가상환경의 같은 형식 바이트코드와 npm `file:` 의존성의 복사본도 검사합니다. npm은 프로젝트 안의 Git 추적 원본과 내용이 같은 최상위 `index.js` 및 `package.json`만 지원합니다. 의존성 트리 전체 삭제는 지원하지 않습니다.
- 적용 대상은 개발 루트 안의 일반 Git 저장소에서 HEAD와 인덱스가 추적하지 않고 Git이 무시하는 일반 파일입니다. 다른 등록 프로젝트, 워크트리, 하드 링크, 링크·정션 경로와 설정 파일을 보호합니다. 관리 서버가 실행 중이거나 상태 기록을 확인할 수 없으면 모든 이동을 건너뜁니다. 외부에서 직접 실행한 서버·빌드·편집기와는 잠금을 공유하지 않으므로 작업을 멈춘 뒤 적용하세요.
- 희소 파일·압축·파일시스템 메타데이터 때문에 표시 용량과 실제 할당량은 다를 수 있습니다. 조회 도중 외부 프로세스가 파일을 변경하면 집계 시점도 달라집니다.

## 로컬 설정 백업

```sh
dev backup create                         # 저장 범위와 ID 미리보기
dev backup create --apply
dev backup create --include-servers --apply
dev backup list
dev backup verify <ID>
dev backup restore <ID> --dry-run
dev backup restore <ID> --apply
```

파일은 설정 디렉터리의 `backups/<SHA-256 ID>.json`에 저장합니다. 같은 내용은 같은 ID를 사용합니다. `projects.toml`, `local.toml`과 존재하는 `workspaces.toml`의 검증된 필드만 재직렬화합니다. 주석과 원래 서식은 제외합니다. `--include-servers`는 npm·pnpm·yarn·bun의 `run dev`, 현재 디렉터리, 선택적 포트로 구성된 실행 설정만 허용합니다. 다른 실행 인자나 프로그램이 있으면 해당 백업을 거부합니다.

환경변수·비밀 파일(`env.toml`), 런타임 상태, 로그와 프로젝트 코드는 저장하지 않습니다. 스냅샷은 **암호화되지 않은 로컬 파일**이며 프로젝트 이름·별칭·장치 경로·저장소 주소는 포함합니다. 이런 일반 설정 필드에 비밀을 넣지 마세요. ID로 손상을 확인할 수 있으며 작성자 인증 기능은 없습니다. 장치 절대 경로도 보존하므로 다른 장치에 옮겼다면 사용 전에 확인하세요.

복원은 전체 스냅샷의 체크섬·버전·파일 허용 목록·TOML 스키마를 확인한 뒤 누락된 파일만 생성합니다. 내용이 같은 기존 설정은 주석까지 보존합니다. 어느 한 파일이라도 충돌하면 쓰기 전에 중단합니다. 되돌리려는 충돌 파일은 사용자가 먼저 별도로 보관해야 합니다. 적용 중 파일 설치가 실패하면 이번에 생성한 파일을 회수합니다. 프로세스 강제 종료로 일부 파일만 생성되었다면 같은 ID로 다시 실행할 수 있습니다.

## Git 동기화

`dev git status`로 등록된 저장소의 브랜치, staged·unstaged·untracked 파일 수와 로컬 추적 참조 기준 ahead/behind를 확인합니다. 이름 또는 별칭을 주면 한 곳만 봅니다. 기존 `dev status`와 설정 파일을 이전하는 `dev sync export/import`도 그대로 사용할 수 있습니다.

```sh
dev git status
dev git status wg
dev git sync wg
dev git sync wg --apply
dev git sync --dry-run
```

새 Git·브랜치·워크트리 변경 명령은 기본값과 `--dry-run`에서 계획만 보여 줍니다. 이때 원격을 조회하지 않으므로 아직 가져오지 않은 커밋 수는 알 수 없습니다. `--apply`를 붙이면 상태를 새로 검사합니다. Git 관리 명령의 상태 조회는 선택적 인덱스 잠금과 Git 전송을 끄며, 외부 clean 필터가 필요한 파일은 보수적으로 변경으로 표시될 수 있습니다.

동기화는 현재 브랜치의 upstream 하나를 fetch하고, HEAD와 작업 상태를 다시 확인한 뒤 fast-forward만 적용합니다. 로컬 커밋이 앞서 있거나 양쪽이 분기되었을 때, upstream이 없거나 사라졌을 때, detached HEAD, 진행 중인 merge·rebase 등, 미커밋·미추적 파일이 있으면 이유를 표시하고 건너뜁니다. 이미 최신인 브랜치는 `[최신]`으로 표시합니다. fetch 후 갱신을 중단하면 가져온 객체와 추적 참조는 남습니다. 무시 파일과 갱신 내용이 충돌하면 파일을 보존합니다.

이름을 생략한 일괄 실행은 workspace를 건너뜁니다. 누락된 경로, Git 저장소가 아닌 repo 항목, fetch 오류가 있어도 다음 항목을 처리합니다. 마지막 줄에 정상·건너뜀·실패 건수를 출력합니다. 정상과 보호를 위한 건너뜀만 있으면 종료 코드 0, 실행 실패가 있으면 1, 잘못된 인자나 미등록 이름이면 2입니다.

## 브랜치와 연결 워크트리

```sh
dev branch list wg
dev branch create wg 기능/검색 --apply
dev branch switch wg 기능/검색 --apply
dev branch switch wg main --apply
dev worktree add wg "검색 검토" 기능/검색 --apply
dev worktree list wg
dev worktree remove wg "검색 검토" --dry-run
dev worktree remove wg "검색 검토" --apply
dev branch delete wg 기능/검색 --apply
dev worktree add wg "별도 작업" 기능/문서 --new --apply
```

`branch create`는 현재 커밋에서 브랜치만 만듭니다. 전환하려면 `switch`를 사용하세요. 삭제 대상은 현재 HEAD와 지정된 upstream에 병합되어 있어야 합니다. 다른 워크트리나 현재 워크트리가 사용 중인 브랜치는 삭제할 수 없습니다. 브랜치 변경 전에는 진행 중인 Git 작업과 미저장 파일을 검사합니다.

`worktree add <저장소> <경로> <브랜치>`는 기존 로컬 브랜치를 연결합니다. `--new`를 주면 현재 커밋에서 새 브랜치를 만듭니다. 상대 경로는 명령을 실행한 폴더 기준입니다. 저장소 밖의 기존 상위 폴더에서 아직 존재하지 않는 경로를 지정하세요. 예시의 작업 폴더 이름은 **등록한 저장소의 형제 경로**가 되도록 그 상위 폴더에서 실행합니다.

제거는 목록에 표시된 연결 워크트리 루트만 받습니다. 기본·잠김 워크트리, 소유 저장소나 관리 경로의 역방향 연결이 다른 대상, 정션·심볼릭 링크를 지나는 경로는 보호합니다. 변경·미추적·무시 파일, 링크나 특수 파일, 인덱스에서 변경 검사를 생략한 파일이 있어도 제거를 중단합니다. 제거 후 브랜치는 남습니다. 별도 브랜치가 보존하지 않은 detached HEAD 커밋도 보호합니다. 외부 편집기와 다른 Git 도구에서 동시에 대상 파일이나 경로를 바꾸지 않는 상태에서 적용하세요.

PowerShell·zsh 완성에는 새 하위 명령과 옵션이 포함됩니다. Git 2.51에서 검증했으며 동기화와 워크트리 목록에는 각각 Git의 `fetch --porcelain`, `worktree list --porcelain -z` 지원이 필요합니다.

## 대시보드

`dev dashboard`에서 각 프로젝트의 Git 브랜치와 staged·unstaged·untracked 수, 서버 상태, 실제 TCP 리스너, 예상 포트와 실행 설정 출처를 확인합니다. 자동 감지나 설정 검증이 실패하면 `설정 필요`가 표시됩니다. `dev config <이름>`으로 원인을 확인하세요. VS Code 작업 공간은 파일 하나가 여러 저장소를 포함할 수 있어 Git 집계 대신 유형을 표시합니다.

대화형 화면에서는 5개씩 표시합니다. `n`(다음), `p`(이전), `r`(새로고침), `q`(종료)를 입력하고 Enter를 누르세요. `dev dashboard --once`와 파이프로 연결한 `dev dashboard`는 전체 목록을 한 번 출력합니다.

## 장치별 서버 설정

아래 예시는 `wg`가 가리키는 프로젝트의 `웹 앱/server.js`를 Node로 실행합니다.

```sh
dev config wg
dev config wg set --program node --cwd "웹 앱" --arg server.js --arg=--port --arg 4200 --port 4200 --dry-run
dev config wg set --program node --cwd "웹 앱" --arg server.js --arg=--port --arg 4200 --port 4200
dev config wg show
dev restart wg
dev config wg unset
```

`set`은 해당 프로젝트의 실행 설정 전체를 교체합니다. 각 인자에 `--arg`를 한 번씩 쓰세요. 프로그램 위치, 작업 디렉터리, 인자 형식과 포트 범위를 검증한 뒤 정식 이름으로 `servers.toml`에 저장합니다. `--port`는 서버가 열어야 할 포트이므로 필요한 경우 서버 인자도 지정하세요. 조회 시 프로그램·인자·경로·예상 포트와 출처를 표시합니다. 비밀은 인자에 직접 쓰지 말고 환경 변수에 넣으세요. `unset`은 설정을 제거하고 자동 감지를 다시 사용합니다. 감지할 실행 스크립트가 없으면 다음 시작 전에 설정이 필요합니다. 설정 변경은 다음 시작이나 재시작에 적용됩니다.

## 프로젝트 환경 변수

```sh
dev env set wg API_TOKEN
dev env list wg
dev restart wg
dev env remove wg API_TOKEN
```

터미널에서 `set`을 실행하면 값을 숨겨 입력받습니다. 자동화에서는 UTF-8 표준입력을 사용하세요. 예를 들어 macOS에서 `dev env set wg API_TOKEN --stdin < "$HOME/.secrets/wg-token"`으로 준비한 파일을 읽습니다. PowerShell에서는 `Get-Content -Raw -Encoding UTF8 $tokenFile | dev env set wg API_TOKEN --stdin`을 사용할 수 있습니다. Windows PowerShell 5.1에서 비ASCII 값을 파이프로 보낼 때는 해당 세션에서 `$OutputEncoding = [Text.UTF8Encoding]::new($false)`로 설정하세요. 끝의 줄바꿈 하나(LF 또는 CRLF)를 제거하고 중간 줄바꿈은 유지합니다. 키는 영문자 또는 밑줄로 시작하고 영숫자·밑줄만 허용합니다. 대소문자만 다른 키는 함께 등록할 수 없습니다.

값은 장치 설정 디렉터리의 **평문 `env.toml`**에 저장됩니다. macOS에서는 새 파일 권한이 0600이고 Windows에서는 새로 저장한 파일에 소유자와 SYSTEM만 허용하는 보호 ACL을 설정합니다. 사용자만 접근할 수 있는 설정 폴더를 사용하세요. OS 키체인이나 암호화 저장소는 사용하지 않습니다. 같은 계정의 프로그램, 관리자, 백업은 값을 읽을 수 있습니다. `env list`는 키와 고정 마스크만 표시합니다. CLI는 변수를 개발 서버 프로세스에만 추가하며 같은 키의 상속값을 덮어씁니다. 장치 환경 변수를 전달하는 실행에서는 stdout과 stderr 대신 안내 한 줄만 로그에 남깁니다. 이전 버전에서 남긴 로그는 그대로 보존됩니다. 서버 상태 파일, 명령 미리보기, 진단, 공유 목록에는 장치 변수를 기록하지 않습니다. `env set/remove --dry-run`은 값을 입력하거나 저장하지 않고 대상과 키를 확인합니다.

## 여러 서버를 그룹으로 관리

`workspace` 그룹은 이 장치의 서버 묶음입니다. VS Code의 `.code-workspace` 파일은 별도 등록 유형이며 그룹 멤버가 될 수 있습니다. 아래 예시에서는 등록된 프로젝트 `wg`와 `sample`를 사용합니다.

```sh
dev workspace create desk wg sample --dry-run
dev workspace create desk wg sample
dev workspace list
dev workspace show desk
dev workspace up desk --dry-run
dev workspace up desk
dev workspace status desk
dev workspace restart desk
dev workspace down desk
dev workspace edit desk wg
dev workspace remove desk
```

멤버는 정식 이름으로 저장합니다. 별칭으로 같은 프로젝트를 두 번 추가하면 오류입니다. `edit`는 전체 멤버 목록을 교체합니다. 그룹 이름은 대소문자를 구분하지 않습니다. 변경과 서버 실행·종료에는 `--dry-run`을 사용할 수 있습니다.

그룹 시작은 실행 구성과 예상 TCP 포트의 중복·점유를 먼저 검사합니다. 실행 중인 서버는 그대로 둡니다. 일부 시작이 실패하면 이번 호출에서 새로 시작한 서버를 역순으로 종료합니다. `down`은 해당 그룹이 시작한 인스턴스만 종료합니다. 다른 그룹이나 개별 `up`으로 시작한 서버와 외부 리스너는 유지됩니다. 그룹 소유 서버를 멤버에서 빼거나 그룹을 삭제하려면 먼저 종료하세요. `workspace restart`는 그룹 소유 서버를 순차 재시작하고 정지 멤버를 시작합니다. 이미 끝난 재시작은 되돌릴 수 없으며 재시작 도중 실패한 멤버가 정지할 수 있습니다. `status`로 확인한 뒤 설정을 수정하고 다시 실행하세요. 개별 `dev restart`로 교체한 인스턴스는 개별 관리 대상으로 바뀝니다. 예상 포트가 없는 서버는 실제 포트를 실행 전 검사할 수 없습니다.

그룹은 `workspaces.toml`에 저장합니다. 세 장치 전용 파일(`servers.toml`, `env.toml`, `workspaces.toml`)의 CLI 변경은 잠금 후 같은 디렉터리에서 원자적으로 교체하며 `sync`로 전송하지 않습니다. 이름으로 저장한 장치 설정은 공통 목록에서 프로젝트를 제거한 뒤에도 남습니다. 같은 이름을 다른 프로젝트에 다시 사용할 때는 먼저 환경 변수·실행 설정과 그룹 멤버를 정리하세요.

## 셸 자동완성

PowerShell에서는 다음 명령으로 현재 세션에 명령·옵션 완성을 등록합니다. 계속 사용하려면 이 한 줄을 본인 프로필에 추가하세요.

```powershell
dev completion powershell | Out-String | Invoke-Expression
```

zsh에서는 완성 함수를 만들어 `fpath`에 등록합니다. `fpath`와 `compinit` 두 줄을 `~/.zshrc`에 넣으면 다음 세션에도 적용됩니다. 이미 `compinit`을 호출하는 경우 그 앞에서 `fpath`를 설정하세요.

```zsh
mkdir -p ~/.zsh/completions
dev completion zsh > ~/.zsh/completions/_dev
fpath=(~/.zsh/completions $fpath)
autoload -Uz compinit && compinit
```

`dev workspace <Tab>`, `dev dashboard --<Tab>`으로 확인하세요. 스크립트는 생성한 버전의 명령·옵션을 완성합니다. 버전 변경 후 다시 생성하세요.

## 개발 서버 관리

기존 `projects.toml`과 `local.toml`을 그대로 사용합니다. 기존 목록의 프로젝트와 별칭이 모두 같은 이름으로 조회됩니다. 서버는 프로젝트의 실행 파일과 의존성이 준비된 장치에서 시작하세요. 저장소의 개발 스크립트는 해당 저장소의 코드를 실행합니다.

**Windows · PowerShell** — `wg`의 서버를 시작하고, 다른 터미널에서 같은 설정으로 상태를 확인하거나 종료할 수 있습니다.

```powershell
dev up wg --dry-run
dev up wg
dev ps
dev ports
dev logs wg --tail 30
dev down wg
```

**macOS · 터미널** — 다음 명령은 같은 대상을 재시작합니다. `logs --follow`에서 Ctrl+C를 누르면 로그 조회만 끝납니다.

```sh
dev restart widget --dry-run
dev restart wg
dev logs wg --tail 20 --follow
dev down wg --dry-run
dev down wg
```

### 실행 프로그램 선택

일반 Node 저장소에는 별도 파일이 필요하지 않습니다. 저장소 루트의 `package.json`에 비어 있지 않은 `scripts.dev`가 있으면 `packageManager`와 npm·pnpm·Yarn·Bun의 잠금 파일 또는 `pnpm-workspace.yaml`을 확인합니다. 관리자가 하나로 정해지면 해당 프로그램으로 `run dev`를 실행합니다. 단서가 전혀 없으면 npm을 사용합니다. 표시된 관리자가 PATH에 없거나 단서끼리 충돌하면 원인을 안내합니다. 개발 의존성 설치는 각 프로젝트에서 먼저 수행하세요.

다른 프로그램, 모노레포의 하위 앱, 작업 공간 파일은 설정 디렉터리에 **장치 전용 `servers.toml`**을 두세요. 아래 예시는 `웹 앱/server.js`가 `--port`를 지원하는 프로젝트용입니다. 테이블 키에는 목록의 정식 이름을 정확히 씁니다. 실행할 때는 별칭도 사용할 수 있습니다. [Windows 예시](examples/servers.windows.toml) · [macOS 예시](examples/servers.macos.toml)

```toml
[servers.widget]
program = "node"
args = ["server.js", "--port", "4200"]
cwd = "웹 앱"
port = 4200
```

- `program`은 PATH의 프로그램 이름 또는 절대 경로입니다. 인자는 문자열 배열에 각각 적습니다. 공백·한글 경로에 셸용 따옴표를 덧붙일 필요가 없습니다. Windows 명시 설정에는 네이티브 실행 파일을 사용하세요. 자동 감지한 패키지 관리자는 고정 인자로 일반적인 `.cmd` 래퍼도 지원합니다.
- `cwd`를 생략하면 저장소 디렉터리를 사용합니다. 상대 경로는 저장소 또는 작업 공간 파일의 상위 디렉터리를 기준으로 풉니다. 작업 공간에는 `cwd`를 명시해야 합니다. 절대 경로와 `~/` 경로도 가능합니다.
- 선택적인 `port`는 **예상 TCP 리스닝 포트**입니다. 실제 포트는 프로젝트 인자나 프로젝트 설정에서 지정하세요. 시작 전에 충돌 여부를 확인하고 실행한 그룹이 해당 포트를 열 때까지 최대 20초 기다립니다. 포트를 생략하면 약 0.65초 동안 조기 종료를 확인하고 반환합니다. 이후 실제 리스너는 `ps`와 `ports`로 확인하세요.
- `sync export/import`와 `bootstrap`은 실행 설정을 공유하거나 서버를 시작하지 않습니다. 새 장치에서는 필요한 실행 설정을 직접 작성하세요. 계획과 상태에는 인자와 환경 변수 값을 기록하지 않습니다.

### 상태, 로그, 종료 범위

`ps`는 프로젝트별 상태, 시작한 프로그램의 PID, 그 자식까지 포함한 실제 TCP 포트를 보여줍니다. `ports`는 IPv4·IPv6 리스너별 주소, 포트, 소유 PID·프로세스와 관리 프로젝트를 표시합니다. `-`는 확인된 관리 대상이 없는 경우이고 `?`는 소유 프로그램명을 읽을 권한이 없는 경우입니다. macOS에서는 시스템 `lsof`가 현재 사용자에게 보여 주는 리스너가 표시됩니다.

`up`은 중복 실행을 거부합니다. `restart`는 새 실행 구성과 포트 충돌을 확인한 뒤 기존 서버를 종료합니다. 새 프로그램 자체가 시작 중 실패하면 `failed`와 로그를 확인하고 설정을 고친 뒤 `up`을 다시 실행하세요. `down`은 이미 정지한 대상에도 사용할 수 있습니다. 목록에서 제거한 서버는 원래 정식 이름으로 종료하거나 로그를 볼 수 있습니다.

Windows에서는 콘솔에서 분리된 감시 프로세스가 Job Object를 소유합니다. macOS에서는 감시 프로세스가 새 세션과 프로세스 그룹을 만듭니다. 종료는 해당 실행의 그룹에만 적용하며 강제 종료이므로 서버의 종료 훅 실행은 보장되지 않습니다. 서버 명령은 **포그라운드 모드**로 실행하세요. macOS에서 자식이 스스로 세션·그룹을 벗어나는 데몬, 관리자 권한을 위임하는 외부 서비스, Docker 엔진이 따로 만든 컨테이너는 관리 범위 밖입니다. Windows 호스트가 하위 Job 생성을 금지하면 시작에 실패합니다. 로그아웃·재부팅 후 자동 재실행은 지원하지 않습니다.

감시 잠금이 사라졌지만 실행 기록이 남아 있으면 `ps`에 `stale`로 표시합니다. 디스크의 PID만 보고 종료하지 않습니다. macOS에서 감시 프로세스가 강제로 사라지고 같은 그룹이 여전히 존재하면 수동 확인을 요청합니다. `down`이나 `restart`를 반복해도 확인할 수 없는 PID를 종료하지 않습니다.

프로젝트 밖의 사용자 전용 설정 디렉터리에 `runtime/`을 만들고 실행 기록과 표준 출력·오류를 저장합니다. 터미널을 바꿀 때는 같은 `DEV_CONFIG_DIR`를 사용하세요. 로그는 재시작 시 이어 쓰며 앱이 출력한 내용을 그대로 포함합니다. 로그가 커지면 서버를 정지한 뒤 해당 `runtime/p-…/server.log`를 정리할 수 있습니다. 공유 위치에 설정 디렉터리를 두거나 실행 중에 런타임 파일을 편집하지 마세요.

## 두 PC 사이에서 저장소 복원하기

`sync`, `clone`, `bootstrap`, `doctor --fix`는 기본적으로 계획을 보여줍니다. `--dry-run`도 같은 동작입니다. 계획에서 대상 경로와 복제 주소를 확인하고 같은 명령에 `--apply`를 붙이세요. 계획 단계에서는 Git 서버에 접속하지 않습니다. 공유 폴더를 지정하면 그 파일을 읽는 데 해당 파일시스템을 사용합니다.

**기존 Windows PC → 새 Mac**

1. 기존 PC에서 PowerShell로 실행하세요. 예시의 `F:`는 USB 드라이브입니다. 공통 설정에 주소가 없어도 등록된 실제 경로에서 Git의 origin을 수집합니다.

   ```powershell
   dev sync export "F:\이전\projects.toml"
   dev sync export "F:\이전\projects.toml" --apply
   ```

2. Mac에 같은 드라이브를 연결하고 마운트 이름에 맞춰 실행하세요. 빈 장치에서도 설정 초기화, 목록 병합, 루트 생성, 복제, 진단까지 수행합니다.

   ```sh
   dev bootstrap --root "$HOME/dev" --editor code --from "/Volumes/DEV/이전/projects.toml"
   dev bootstrap --root "$HOME/dev" --editor code --from "/Volumes/DEV/이전/projects.toml" --apply
   dev list
   dev doctor --json
   ```

**기존 Mac → 새 Windows PC**

Mac에서 이미 마운트한 공유 폴더에 저장하세요. Windows에서는 이 폴더를 예를 들어 `S:`로 연결합니다. 아래처럼 목록 가져오기와 복제를 나누면 한 프로젝트부터 확인할 수 있습니다.

```sh
dev sync export "/Volumes/ExampleShare/catalog-export.toml" --dry-run
dev sync export "/Volumes/ExampleShare/catalog-export.toml" --apply
```

```powershell
dev bootstrap --root "D:\개발" --editor code --apply
dev sync import "S:\catalog-export.toml"
dev sync import "S:\catalog-export.toml" --apply
dev clone wg --dry-run
dev clone wg --apply
dev bootstrap
dev bootstrap --apply
```

`wg`는 예시 목록의 `widget` 별칭입니다. `dev clone`은 모든 저장소를 대상으로 합니다. `bootstrap`은 기존 `local.toml`이 있으면 그 루트·편집기·경로 재정의를 유지합니다. 새 장치에서 옵션을 생략하면 기본값은 `~/dev`와 `code`입니다. `dev doctor wg --fix --json`에서 루트 생성과 해당 저장소 복제 계획을 보고 `dev doctor wg --fix --apply --json`으로 실행하면 실제 상태를 다시 점검합니다.

### 공유 파일과 충돌

- 내보낼 파일 이름 또는 이미 있는 폴더를 지정하세요. 폴더를 주면 그 안의 `projects.toml`을 사용합니다. 파일 내용이 같으면 건너뛰고, 내용이 다르면 충돌로 종료하므로 새 이름을 지정하세요.
- 공유본에는 `version = 1`, 프로젝트 이름, `kind`, 상대 `path`, 별칭, 도구 이름과 선택적인 `remote`만 기록합니다. 장치 설정·절대 경로·Git 설정·자유 형식 주석은 공유본에서 제외합니다. 원본 두 TOML은 유지합니다.
- 가져오기는 기존 항목을 유지하며 새 항목이나 비어 있던 복제 주소만 추가합니다. 항목 정의, 이름·별칭 또는 새 경로가 충돌하면 전체 병합을 중단합니다. 충돌한 원본을 검토한 뒤 다시 실행하세요. 기존 장치 파일, 공통 목록의 주석·BOM·줄바꿈을 보존합니다.
- v0.2 목록은 변환 없이 읽습니다. 저장소 항목에 `remote = "https://github.com/example/widget.git"`처럼 직접 추가할 수도 있습니다. 새 필드를 포함한 목록은 v0.3으로 여세요.

### 복제 범위와 진단

- 복제 주소는 DNS 호스트와 소유자/저장소 경로가 있는 HTTPS 주소를 받습니다. 경로는 영문·숫자와 `._-`를 지원합니다. GitHub, GitLab.com, Bitbucket.org의 표준 `git@호스트:소유자/저장소.git` 및 `ssh://git@호스트/...` origin은 HTTPS로 변환합니다. 로컬 경로, 다른 SSH 주소, 포트, 사용자 정보, 쿼리, 조각 식별자, 복수 origin URL은 자동 수집에서 제외합니다.
- 복제는 장치의 개발 루트 아래 새 경로에만 수행합니다. 기존 저장소, 브랜치, 미커밋 변경은 보존합니다. 같은 경로에 일반 폴더나 파일이 있으면 실패를 표시합니다. 외부 경로 재정의, 연결 경로, 다른 저장소 안의 목적지는 직접 준비하세요. Git 작업 공간 파일은 소속 저장소를 복제하면 함께 복원됩니다. 별도로 관리하는 파일은 직접 복사하세요.
- 새 복제에는 전역 Git 설정, 자격 증명 도우미, 훅, 템플릿, URL 재작성, HTTP 리디렉션을 사용하지 않습니다. 인증이 필요한 저장소는 원하는 위치에 직접 복제하거나 신뢰하는 로컬 미러를 지정하세요. 하위 모듈, LFS 객체, 미푸시 커밋, 변경 파일, 장치별 작업 트리 연결까지 이전하는 백업 기능은 제공하지 않습니다.
- 오프라인에서는 미러에 주소의 호스트와 경로를 그대로 구성하세요. 예를 들어 위 주소의 bare 저장소 위치는 `D:\미러\github.com\example\widget.git`입니다. `dev clone widget --mirror-dir "D:\미러" --apply` 또는 `dev bootstrap --mirror-dir "/Volumes/DEV/mirrors" --apply`로 복제합니다. 미러에서 실패하면 그 결과를 표시하고, 새 저장소의 origin은 공통 HTTPS 주소로 설정합니다.
- `planned`는 예정, `applied`는 완료, `skipped`는 기존 저장소·복제 정보 없음·수동 작업 공간, `failed`는 경로 충돌이나 실제 실패를 뜻합니다. 일괄 복제는 다른 항목을 계속 처리합니다. 원인을 해결하고 재실행하면 완료한 저장소를 건너뜁니다. 빈 상위 디렉터리는 남을 수 있습니다.
- 진단은 누락 도구·편집기·작업 공간의 해결 안내를 제공합니다. `doctor --fix --json`은 기존 JSON에 `actions`를 추가합니다. `bootstrap`과 `doctor --fix` 미리보기의 진단 및 종료 코드는 **현재 장치 상태** 기준입니다. 새 PC에서 루트가 아직 없으면 생성 계획과 함께 코드 1을 반환할 수 있습니다.
- 공유 파일은 4 MiB 이하의 TOML을 사용하세요. 설정과 복제 경로는 사용자가 관리하는 일반 폴더를 사용합니다. 공유 폴더에서 원자적 새 파일 게시를 지원하지 않으면 로컬 파일로 내보낸 뒤 직접 옮기세요.

## 대상 등록과 열기

`dev init`에서 개발 루트와 편집기를 입력합니다. 기존 개발 폴더를 지정하고 후보 목록에서 저장할 번호를 공백이나 쉼표로 구분해 입력하세요. `*`는 전체를 선택하고 Enter는 빈 목록으로 시작합니다. 루트 자신과 아래 세 단계에서 Git 저장소와 `.code-workspace` 파일을 찾습니다. 작업 트리의 파일형 `.git`도 인식합니다. 저장소 내부, 숨김 폴더, 의존성·빌드 폴더 및 연결 경로는 탐색에서 제외합니다.

두 옵션을 함께 주면 후보 탐색 없이 빈 목록으로 초기화합니다. CI나 파이프에서 처음 설정할 때는 두 옵션을 모두 지정하세요. 이미 있는 설정 파일은 재실행해도 보존하며, 파일 하나만 있으면 나머지를 만듭니다.

```powershell
dev init --root "E:/개발 프로젝트" --editor code
```

```sh
dev init --root "$HOME/개발 프로젝트" --editor code
```

루트를 탐색하고 필요한 항목을 등록하세요. 아래 예시는 개발 루트에서 실행합니다. 상대 인자는 현재 디렉터리 기준입니다.

```sh
dev scan
dev add "work/widget/widget" --name widget --alias wg --dry-run
dev add "work/widget/widget" --name widget --alias wg
dev add "work/sample/sample-desktop.code-workspace" --name sample
dev status wg
dev status
dev remove widget --dry-run
dev remove widget
```

`scan`은 등록하지 않고 발견한 경로와 실행할 `dev add` 명령을 출력합니다. 깊이 제한 없이 저장소 내부와 `.workspaces`도 확인하며, 기타 숨김 이름 및 의존성·빌드 폴더는 건너뜁니다. 디렉터리 정션과 심볼릭 링크는 대상 자체가 후보인지 확인하고 그 아래로 재귀하지 않습니다. 이미 등록한 경로, 같은 실제 위치로 가는 연결, 이름·별칭이 겹치는 후보를 구분합니다. 후보끼리 이름이 같은 경우에도 각각 다른 `--name`을 제안합니다.

`add`는 Git 최상위 디렉터리(별도 작업 트리 포함) 또는 읽을 수 있는 `.code-workspace` 파일을 받습니다. 작업 공간은 주석과 끝 쉼표를 허용하는 JSON 객체입니다. `folders`가 있으면 각 항목에 문자열 `path` 또는 `uri`가 필요합니다. 기본 이름은 디렉터리명 또는 확장자를 뺀 파일명입니다. `--alias`를 반복해 별칭을 지정할 수 있습니다. 루트 안의 대상은 공통 설정에 상대 경로로 저장합니다. 외부 대상은 공통 설정에 파일·폴더 이름을, 장치 설정의 `paths`에 실제 위치를 저장합니다.

`status`는 각 저장소의 브랜치, 인덱스에 스테이징된 변경, 작업 트리의 미스테이징 변경, 미추적 **파일** 수를 보여줍니다. 한 파일에 두 종류의 변경이 있으면 각각 집계합니다. 이름 변경은 한 건입니다. upstream이 있으면 로컬 추적 참조를 기준으로 ahead/behind를 계산하므로 마지막 fetch 시점에 따라 원격과 차이가 날 수 있습니다. 네트워크 동기화 없이 최초 커밋 전과 detached HEAD도 표시합니다. 작업 공간은 파일 상태만 표시합니다. 한 대상에서 오류가 나도 나머지 결과까지 출력하고 종료 코드 1을 반환합니다.

`remove`는 공통 목록과 해당 대상의 `paths`·`legacy_paths` 항목만 해제합니다. 누락된 대상도 해제할 수 있고 프로젝트 디렉터리, 작업 공간 파일, 정션과 Git 데이터는 그대로 유지됩니다. `init`, `add`, `remove`에 `--dry-run`을 주면 변경을 미리 봅니다. 이미 처리된 등록이나 해제를 반복하면 중복 또는 미등록 오류로 끝납니다.

설정 변경은 같은 디렉터리의 임시 파일을 동기화한 뒤 원자적으로 교체합니다. `add`와 `remove`는 설정 디렉터리의 `.dev-cli.lock`으로 동시 쓰기를 직렬화합니다. 이 잠금 파일은 첫 변경 명령 이후 유지됩니다. 두 TOML을 함께 갱신할 때는 복구 기록을 먼저 기록합니다. 저장 중 프로세스가 종료되면 `dev recover --apply`로 복구할 수 있습니다. 손상된 카탈로그 TOML은 `dev recover --backup <ID>`로 미리 보고 `--apply`로 복원하세요. 유효한 파일은 유지하고 손상된 원문을 설정 폴더의 `.damaged-<SHA256>`에 보관합니다. 커밋 전이면 원래 설정을 복원한 뒤 재시도하고, 커밋 후이면 완료된 설정을 유지합니다. 수동 편집과 겹쳐 복구 기록과 파일이 다르면 자동 덮어쓰기를 중단합니다.

공통 목록 형식은 0.1과 같은 `version = 1`입니다. 직접 편집할 때는 아래와 같이 작성합니다.

```toml
[projects.widget]
kind = "repo"
path = "work/widget/widget"
aliases = ["wg"]
tools = ["git"]

[projects.sample]
kind = "workspace"
path = "work/sample/sample-desktop.code-workspace"
```

```sh
dev list                   # 이름, 별칭, 유형, 존재 여부, 적용된 경로
dev open                   # 대화형 터미널에서 번호 선택 또는 검색
dev open WG --dry-run      # 앱을 띄우지 않고 프로그램과 인자를 확인
dev open widget           # 주 저장소 폴더 열기
dev open sample            # .code-workspace 파일 열기
dev doctor wg              # 공통 항목과 해당 프로젝트만 점검
dev doctor --json          # 전체 결과를 JSON으로 출력
```

이름과 별칭은 대소문자를 무시하고 정확히 매칭합니다. `example-lab`, `example_lab`, `examplelab`은 각각 별도 이름입니다. `open` 메뉴에서 이름의 일부를 입력하면 후보가 줄어듭니다. 비대화형 실행에는 이름이 필요합니다. `open`은 설정, 대상, 편집기를 확인하고 Git이나 선택 도구를 검사하지 않습니다.

## 설정 파일

| 파일 | Windows 기본 위치 | macOS 기본 위치 |
| --- | --- | --- |
| 공통 목록 | `%USERPROFILE%\.config\dev\projects.toml` | `~/.config/dev/projects.toml` |
| 장치 설정 | `%USERPROFILE%\.config\dev\local.toml` | `~/.config/dev/local.toml` |

`DEV_CONFIG_DIR`를 설정하면 두 파일을 모두 해당 폴더에서 읽습니다. 공통 목록만 다른 장치와 공유할 수 있습니다. 전체 예시는 [공통 목록](examples/projects.toml), [Windows 장치 설정](examples/local.windows.toml), [macOS 장치 설정](examples/local.macos.toml)에 있습니다.

`projects.toml`은 `version = 1`과 `[projects.이름]` 항목으로 구성합니다. `kind`와 `path`는 필수이고 `aliases`, `tools` 및 저장소의 `remote`는 선택입니다. 공통 경로에는 루트 기준 상대 경로를 쓰세요. 절대 경로와 상위 폴더 이동은 설정 오류입니다. 도구에는 `node`, `cargo`처럼 PATH에서 찾을 단일 프로그램 이름을 지정합니다. `doctor`는 공통 목록이 지정한 프로그램의 설치 경로를 확인합니다. 공유 파일의 이름만으로 프로그램을 실행하지 않습니다.

장치별 예시는 다음과 같습니다.

```toml
root = "~/dev"
editor = "code"

[paths]
widget = "~/별도 저장소/위젯"

[legacy_paths]
widget = ["~/예전 작업/위젯"]
```

`paths`는 공통 경로보다 우선하며 프로젝트의 정식 이름을 사용합니다. 장치별 경로는 절대 경로, `~/` 경로, 또는 루트 기준 상대 경로로 지정할 수 있습니다. `root` 자체는 절대 경로나 `~/` 경로로 지정하세요. `legacy_paths`는 예전 위치의 정션이나 심볼릭 링크가 예상 대상을 가리키는지 확인할 때 사용합니다.

편집기 기본값 `code`는 Windows에서 VS Code의 `Code.exe`를, macOS에서 PATH의 `code` 또는 설치된 Visual Studio Code 앱을 찾습니다. Windows에서는 실행 파일 절대 경로, macOS에서는 실행 파일 또는 `.app`의 절대 경로도 지정할 수 있습니다. 폴더는 다른 편집기로 열 수 있고, `.code-workspace`는 VS Code 또는 Insiders로 엽니다. 성공은 열기 요청을 전달한 시점입니다.

## 진단 결과

`doctor`는 설정, 루트 접근, Git, 편집기, 대상의 경로와 선언된 도구를 점검합니다. 저장소에서는 `git rev-parse --show-toplevel` 결과를 실제 디렉터리와 비교합니다. 별도 작업 트리는 그 디렉터리 자체가 Git 루트입니다. 같은 실제 디렉터리를 가리키는 정션은 Git 검사를 재사용합니다. 예전 연결이 끊어졌거나 다른 위치를 가리키면 경고를 출력합니다. 개발 루트에 접근할 수 없으면 그 아래의 경로 검사를 생략하고 독립된 도구 및 외부 경로 점검은 계속합니다.

실행 파일 탐색과 버전 명령에는 각각 4초 제한이 있습니다. 기본 `doctor`는 읽기 전용입니다. `--fix`와 `bootstrap`은 Git·편집기 실행 경로와 저장소의 로컬 Git 메타데이터를 검사합니다. 일반 `doctor`는 Git·장치 편집기의 버전과 Git 최상위 경로도 조회합니다. JSON 결과에는 `schema_version`, `checks`, `summary`가 있습니다. 각 검사에는 `id`, `project`, `status`, `message`, `hint`가 있으며 공통 검사의 `project`와 안내가 없는 `hint`는 `null`입니다.

| 종료 코드 | 의미 |
| --- | --- |
| 0 | 성공. 진단 경고만 있어도 0 |
| 1 | 진단 오류, 접근 실패, 편집기 실행 실패 |
| 2 | 잘못된 인자, 미등록 이름 또는 잘못된 설정 |

## 개발 검증

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

테스트는 임시 설정, 임시 Git 저장소와 작업 트리를 사용합니다. Windows에서는 디렉터리 정션을, macOS에서는 심볼릭 링크를 만들어 정상·오연결·끊김 동작을 확인합니다.

`cargo test --release --test integrations`는 임시 `DEV_CONFIG_DIR`와 PATH에 놓인 테스트용 `gh`·`orca` 실행 파일로 연동을 검증합니다. GitHub 대상 지정, 인증·접근 오류, PR 번호별 CI, 시간 초과, 숨겨진 Orca 등록, 중복 경로, 작업 공간 선택과 활성화 요청 인자를 검사합니다.

`cargo test --release --test git_management`는 로컬 bare 원격과 임시 `DEV_CONFIG_DIR`에서 릴리스 바이너리를 실행합니다. 미리보기 전후의 저장소 내용과 인덱스 수정 시각, fast-forward와 재실행, 분기·원격 이력 변경·일괄 실패, 브랜치와 연결 워크트리의 보존 조건을 검사합니다.

`cargo test --release --test servers`는 임시 루트에서 TCP 서버와 별도 비관리 서버를 실행해 별칭, 포트 소유권, 자식 종료, 동시 시작, 재시작, 로그, 조기 종료 및 복구를 검사합니다. Node와 npm이 있는 장치에서는 `cargo test --release --test servers npm_project_without_device_override -- --ignored`로 별도 서버 설정 없는 Node 실행도 검사할 수 있습니다.

`cargo test --release --test migration`은 실제 릴리스 바이너리로 두 장치의 설정과 루트를 따로 만들어 실행합니다. 로컬 Git 미러에서 복제하고 별칭, 작업 공간, 출처 수집, 비밀 포함 주소 제외, 충돌·실패 후 재실행, 원본 보존과 JSON 복구 결과를 검사합니다.

Node와 npm이 있는 환경에서는 `cargo test --release --locked -- --include-ignored`로 전체 릴리스 검증을 실행할 수 있습니다. 서버 테스트는 임시 `DEV_CONFIG_DIR`에서 환경 변수 전달과 마스킹, 대시보드 한 번 출력, 완성 스크립트, 그룹 멤버의 동시 실행 상태와 순차 재시작, 포트 충돌, 부분 실패 롤백, 기존 서버 보존을 확인합니다.
