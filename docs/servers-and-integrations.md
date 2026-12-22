# 개발 서버와 외부 도구 연동

## 서버 시작과 종료

아래의 `demo`는 등록한 프로젝트 이름입니다. 해당 프로젝트에서 사용하는 런타임, 패키지 관리자와 의존성을 먼저 준비하세요. Node 저장소에 `scripts.dev`가 있으면 패키지 관리자 설정과 잠금 파일에서 실행 명령을 찾습니다.

```sh
dev config demo
dev up demo --dry-run
dev up demo
dev ps
dev logs demo --tail 30
dev down demo
```

저장소 폴더나 그 하위 폴더에서는 `dev up`, `dev down`, `dev restart`, `dev logs`의 이름을 생략할 수 있습니다. 현재 폴더가 속한 등록 프로젝트를 고르고 `현재 폴더의 프로젝트: demo`처럼 표시합니다. 등록 경로가 겹치면 가장 안쪽 프로젝트를 고릅니다. 등록되지 않은 폴더, 등록 경로 밖의 연결 워크트리, 같은 폴더가 여러 이름으로 등록된 경우에는 실행하지 않으므로 이름을 지정하세요.

`dev config demo`에서 실행할 프로그램과 작업 폴더를 확인하세요. `dev ports`는 실제 TCP 리스너와 소유 프로세스를, `dev dashboard --once`는 프로젝트별 Git·서버·포트 상태를 보여 줍니다. 서버는 포그라운드 모드로 실행해야 CLI가 실행 그룹을 추적하고 종료할 수 있습니다.

## 장치별 실행 설정

자동 감지가 맞지 않으면 `dev config demo set --help`에서 실행 프로그램, 작업 폴더, 인자와 예상 포트 지정 방법을 확인하세요. 설정은 장치의 `servers.toml`에 저장되고 다음 시작이나 재시작 때 적용됩니다. 예상 포트는 서버가 실제로 열도록 프로젝트에서도 지정하세요. [Windows 예시](../examples/servers.windows.toml) · [macOS 예시](../examples/servers.macos.toml)

`dev up`은 예상 포트가 열릴 때까지 기본 20초를 기다립니다. 기동이 느린 서버는 `--startup-timeout 60`처럼 1~3600초로 늘리세요.

### 한 저장소의 여러 서버 (모노레포)

저장소는 한 번만 등록하고, 하위 앱마다 이름 있는 서버를 추가하세요. 서버 이름은 등록된 프로젝트 이름이나 별칭과 겹치지 않아야 하고(`dev add`도 추가 서버와 겹치는 이름과 별칭을 거부합니다), `--cwd`는 그 프로젝트 기준의 상대 경로입니다.

```sh
dev add C:\Example\demo
dev config demo-api set --project demo --program uv --arg run --arg uvicorn --arg app:app --arg=--port=8080 --cwd api --port 8080 --startup-timeout 60
dev config demo-web set --project demo --program node --arg server.js --cwd web --port 4200
dev up demo-api
dev logs demo-web
```

추가 서버는 `dev up`, `down`, `restart`, `logs`, `env`, `config`, `workspace`에서 프로젝트와 같은 방식으로 쓰며 `dev ps`에서는 프로젝트 아래에 들여 써서 표시됩니다. `dev config demo-api unset`은 추가 서버를 삭제합니다.

추가 서버가 있는 프로젝트는 `dev up demo`로 그 프로젝트의 서버를 모두 시작합니다. compose 서비스, 프로젝트 자체 서버, 추가 서버 순서로 시작하고 `dev down demo`는 반대 순서로 종료합니다. 이미 실행 중인 서버는 그대로 둡니다. `servers.toml`에 프로젝트 자체 서버를 지정하지 않았으면 `scripts.dev`가 있어도 추가 서버만 시작하며, 이때 `dev ps`의 프로젝트 줄에는 추가 서버를 종합한 상태가 표시됩니다. 모두 실행 중이면 `running`, 일부만 실행 중이면 `partial`입니다. 로그는 서버마다 따로 저장되므로 `dev logs demo`는 볼 수 있는 추가 서버의 이름을 알려 줍니다. 자체 서버를 지정해 실행했다면 그 서버의 로그를 표시합니다.

### docker compose 서비스

데이터베이스처럼 compose 파일에 정의한 서비스도 추가 서버로 등록할 수 있습니다. compose 파일은 `--cwd`(기본값은 프로젝트 폴더)에서 찾습니다.

```sh
dev config demo-db set --project demo --compose mariadb --port 3306
dev up demo-db
```

`dev up`은 `docker compose up -d --wait <서비스>`, `dev down`은 `docker compose stop <서비스>`, `dev logs`는 `docker compose logs`를 실행하고, `dev ps`는 `docker compose ps`로 상태와 공개 포트를 표시합니다. 컨테이너는 Docker가 관리하므로 `--port`는 표시용이며 포트 소유 확인은 하지 않습니다. compose 서비스는 `dev workspace` 그룹에 직접 넣을 수 없고, 소속 프로젝트를 넣으면 함께 시작됩니다.

환경 변수가 필요하면 터미널에서 `dev env set demo API_TOKEN`을 실행하고 숨김 입력란에 값을 입력하세요. 값은 사용자 설정 폴더의 **평문 `env.toml`**에 저장되므로 사용자만 접근할 수 있는 폴더를 쓰세요. `dev env list demo`로 등록한 키를 확인한 뒤 `dev restart demo`로 서버에 적용합니다. 환경 변수가 있는 서버의 출력도 로그에 저장되며, 8바이트 이상인 값은 줄 단위로 `********`로 가려집니다. 여러 줄 값은 줄마다 따로 가립니다. 8바이트보다 짧은 값이나 줄은 가려지지 않습니다.

프로젝트에 설정한 환경 변수는 그 프로젝트의 추가 서버와 compose 명령에도 전달됩니다. 같은 이름을 `dev env set demo-api API_TOKEN`처럼 서버에 직접 설정하면 그 값을 씁니다. `dev env list demo-api`는 프로젝트에서 받는 키를 `(프로젝트 demo)`로 표시합니다. compose 서비스의 상태도 시작할 때와 같은 환경 변수로 조회하므로 필수 변수나 `COMPOSE_PROJECT_NAME`을 여기에 저장해 두면 됩니다. compose 명령의 오류에 이 값이 들어 있으면 `********`로 가려집니다. 단, `dev logs`에서는 위의 로그 규칙대로 8바이트 이상인 값만 가립니다.

여러 서버를 함께 시작하려면 등록한 프로젝트나 추가 서버를 `dev workspace create web demo-api demo-web`처럼 그룹으로 묶으세요. `dev workspace up web`으로 시작하고 `dev workspace status web`으로 상태를 봅니다. `dev workspace down web`은 그 그룹이 시작한 서버만 종료합니다.

그룹에 프로젝트를 넣으면 `dev up <프로젝트>`와 같은 서버를 시작합니다. compose 서비스는 누가 시작했는지 기록이 없으므로 그룹의 `down`과 `restart`, 시작 실패 때의 되돌리기가 종료하지 않습니다. 종료하려면 `dev down <서비스 이름>`을 쓰세요.

## GitHub에서 PR 확인하기

Git과 GitHub CLI(`gh`)가 PATH에 있고 github.com 계정이 인증돼 있어야 합니다. 대상은 등록된 로컬 저장소의 github.com origin으로 정해집니다.

```sh
dev gh doctor
dev gh prs demo
```

목록에서 확인한 PR 번호가 12라면 `dev gh checks demo 12`로 검사 상태를 봅니다. GitHub 조회 명령은 읽기 전용이며 `--json`을 지원합니다.

## Orca 작업 공간 열기

Orca CLI가 PATH에 있고 로컬 Orca가 실행 중이어야 합니다. `dev orca doctor`로 연결을 점검한 뒤 `dev orca workspaces demo`에서 작업 공간을 찾으세요.

목록에 `main` 브랜치가 있으면 `dev orca activate demo main`으로 대상을 미리 보고 `--apply`를 붙여 활성화를 요청합니다. 등록 후보가 여럿이면 `--repo-id`로 등록을 지정하고, 브랜치 이름이 겹치면 작업 공간 ID를 사용하세요.
