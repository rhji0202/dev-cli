# dev-cli

Git 저장소와 VS Code 작업 공간을 한 번 등록하면 어느 폴더에서든 `dev open`으로 골라 열 수 있습니다. 새 PC에서는 등록 목록을 가져와 누락된 저장소를 복제할 수 있습니다.

## 설치

**Windows x64 · PowerShell**

```powershell
irm https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.ps1 | iex
```

**macOS (Apple Silicon·Intel) · 터미널**

```sh
curl -fsSL https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.sh | sh
```

설치기는 GitHub에서 최신 정식 릴리스를 받아 사용자 폴더에 설치합니다. 관리자 권한이나 GitHub 계정은 필요 없습니다.

## 처음 설정하고 프로젝트 열기

Git과 편집기(기본값은 VS Code)를 준비한 뒤 새 터미널을 여세요.

1. `dev init`을 실행합니다. 저장소가 들어 있는 기존 폴더를 개발 루트로 지정하고 편집기를 선택합니다. 발견된 목록에서 등록할 번호를 입력합니다.
2. `dev doctor`로 Git, 편집기, 등록 경로를 점검합니다. 오류가 있으면 출력된 안내에 따라 수정합니다.
3. `dev open`을 실행하고 목록에서 열 프로젝트의 번호나 이름을 입력합니다. 다음부터는 이름을 바로 지정할 수 있습니다. 예를 들어 등록 이름이 `demo`라면 `dev open demo`입니다.

목록이 비어 있으면 `dev scan`을 실행하고, 원하는 프로젝트 옆에 표시된 `dev add` 명령으로 등록하세요.

## 업데이트

새 설치에서는 **자동 업데이트가 켜집니다**. 설치 24시간 후부터 일반 명령을 실행할 때 하루 한 번 백그라운드에서 새 버전을 확인하고 적용합니다. `dev update auto off`로 끄고 `dev update auto on`으로 다시 켭니다. 수동 확인은 `dev update`, 적용은 `dev update apply`입니다.

## 더 알아보기

- [프로젝트 등록, Git 동기화, 새 PC로 이전과 백업](docs/projects.md)
- [개발 서버, 포트, GitHub·Orca 연동](docs/servers-and-integrations.md)
- [수동 설치, 서명 검증과 이전 버전 복구](release/INSTALL.md)
- [소스 빌드와 테스트](docs/development.md) · [변경 기록](CHANGELOG.md)
