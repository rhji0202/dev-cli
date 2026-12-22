# 프로젝트 관리와 장치 이전

## 목록에 추가하기

`dev scan`은 개발 루트에서 Git 저장소와 `.code-workspace` 파일을 찾아 등록 명령을 출력합니다. 직접 등록할 때는 Git 저장소의 최상위 폴더나 작업 공간 파일을 지정하세요. 다음은 현재 폴더 아래에 `demo` 저장소가 있을 때의 예입니다.

```sh
dev add ./demo --alias dm
dev list
dev open dm --dry-run
```

`dev open dm`은 위에서 확인한 경로를 편집기로 엽니다. 폴더는 설정한 편집기로, `.code-workspace`는 VS Code 또는 Insiders로 엽니다. `dev remove demo`는 목록에서 등록을 해제하고 프로젝트 파일은 보존합니다. 이 장치에 저장한 그 프로젝트와 추가 서버의 실행 설정, 환경 변수, 실행 기록과 로그는 함께 삭제하므로 먼저 `--dry-run`으로 삭제할 항목의 이름을 확인하세요. 서버가 실행 중이면 해제하지 않고 서버 이름을 알려 줍니다.

공통 목록은 `~/.config/dev/projects.toml`, 이 장치의 개발 루트·편집기·경로 재정의는 같은 폴더의 `local.toml`에 저장합니다. `DEV_CONFIG_DIR`로 설정 폴더를 바꿀 수 있습니다. [공통 목록 예시](../examples/projects.toml) · [Windows 장치 설정](../examples/local.windows.toml) · [macOS 장치 설정](../examples/local.macos.toml)

## Git 상태와 동기화

`dev git status demo`는 브랜치와 변경 파일 수를 보여 줍니다. 앞서거나 뒤처진 커밋 수는 마지막으로 가져온 추적 참조 기준입니다.

```sh
dev git sync demo
dev git sync demo --apply
```

첫 명령에서 계획을 확인하세요. 두 번째 명령은 upstream을 가져와 작업 상태를 다시 검사한 뒤 fast-forward가 가능할 때만 갱신합니다. 미커밋·미추적 파일이나 분기가 있으면 건너뜁니다. fetch는 120초 안에 끝나야 하지만, 작업 파일을 바꾸는 단계는 저장소가 반쯤 갱신되지 않도록 시간 제한 없이 끝까지 실행합니다. 브랜치와 연결 워크트리 작업도 기본값은 미리보기입니다. 각 명령의 옵션은 `dev branch --help`와 `dev worktree --help`에서 확인하세요.

## 새 PC에서 저장소 복원하기

1. 기존 PC의 `~/.config/dev/projects.toml`을 새 PC로 복사합니다. 복제할 저장소 항목에는 `remote = "https://github.com/example/widget.git"`처럼 HTTPS 주소가 있어야 하며, 없는 항목은 복제를 건너뜁니다. 이전 버전의 `dev sync export`로 만든 파일도 그대로 쓸 수 있습니다.
2. 새 PC에서 파일을 둔 폴더로 이동해 `dev bootstrap --from projects.toml`로 복제할 경로를 확인합니다. 처음 설정하는 장치의 기본 루트는 `~/dev`, 편집기는 `code`입니다.
3. `dev bootstrap --from projects.toml --apply`로 목록을 병합하고 누락된 저장소를 복제합니다. `dev doctor`로 결과를 확인하세요. 이미 설정한 PC에 목록을 합칠 때도 같은 명령을 씁니다.

내보낸 목록에는 저장소 주소와 상대 경로가 들어갑니다. 커밋하지 않은 변경, 푸시하지 않은 커밋, 장치별 설정은 별도로 옮기세요. 인증이 필요한 저장소는 직접 복제하거나 `--mirror-dir`로 로컬 미러를 지정하세요. 기존 경로와 충돌하면 경로를 확인한 뒤 다시 실행합니다.

## 설정 백업과 복구

`dev backup create`로 범위를 확인하고 `dev backup create --apply`로 로컬 스냅샷을 저장합니다. 스냅샷은 암호화되지 않으며 프로젝트 이름, 장치 경로와 저장소 주소를 포함합니다. 프로젝트 코드와 `env.toml`은 별도로 관리하세요.

`dev backup list`에서 ID를 찾아 `dev backup restore <ID>`로 복원 계획을 확인합니다. `<ID>`는 실제 ID로 바꾸세요. `--apply`를 붙이면 누락된 설정 파일을 복원하며 기존 내용이 충돌하면 중단합니다. 설정 저장이 중단됐거나 카탈로그가 손상됐다면 `dev recover --help`에서 복구 옵션을 확인하세요.

## 디스크 사용량과 정리

`dev disk`는 등록한 프로젝트를 크기순으로 보여 줍니다. `dev clean demo`로 정리할 파일과 선정 이유를 먼저 확인하세요. 서버·빌드·편집기를 멈춘 뒤 `dev clean demo --apply`를 실행하면 확인된 산출물을 프로젝트 안의 `.dev-clean-recovery-*` 폴더로 옮깁니다. **디스크 공간은 복구 폴더를 직접 비울 때 확보됩니다.** 빌드와 실행을 먼저 확인하세요. 되돌리려면 원래 경로가 비어 있는지 확인하고 파일을 옮기세요.
