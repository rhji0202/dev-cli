# dev-cli 설치와 복구

공개 저장소 `rhji0202/dev-cli`의 GitHub Releases에서 받습니다. GitHub 계정과 `gh`는 필요 없습니다. 지원 대상은 Windows x64(`x86_64-pc-windows-msvc`), Apple Silicon(`aarch64-apple-darwin`), Intel Mac(`x86_64-apple-darwin`)입니다. Windows용 MSVC 실행 파일과 macOS용 Mach-O 파일에는 Authenticode나 Apple Developer ID 서명이 없습니다.

## 한 줄 설치

```powershell
irm https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.ps1 | iex
```

```sh
curl -fsSL https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.sh | sh
```

스크립트는 운영체제와 CPU를 확인하고 최신 정식 릴리스를 Windows `%LOCALAPPDATA%\dev-cli`, macOS `~/dev-cli`에 설치합니다. 다른 위치를 쓰려면 실행 전에 `DEV_CLI_INSTALL_DIR`을 지정하세요. 설치 폴더를 사용자 PATH(Windows 사용자 환경 변수, macOS는 zsh `~/.zshrc`, bash `~/.bash_profile`, 그 밖의 셸 `~/.profile`)의 맨 앞에 한 번만 추가합니다. 이미 설치돼 있으면 덮어쓰지 않고 `dev update apply`를 실행합니다. 설정 폴더(`~/.config/dev` 또는 `DEV_CONFIG_DIR`)는 읽거나 바꾸지 않습니다. 실패하면 임시 파일을 지우고 설치 폴더를 만들지 않습니다.

### 검증 순서

1. 스크립트가 최신 릴리스의 `SHA256SUMS`, `SHA256SUMS.sig`와 해당 버전의 ZIP을 HTTPS로 받습니다.
2. ZIP의 SHA-256을 `SHA256SUMS`와 비교합니다. 서명 검증기가 ZIP 안에 있으므로 이 단계에서는 아직 서명을 확인하지 않습니다.
3. 압축을 푼 `dev-install --release <다운로드 폴더>`가 내장 Ed25519 공개 키로 `SHA256SUMS.sig`를 검증하고 자신의 ZIP 체크섬을 다시 확인합니다. 이어서 앱 매니페스트 서명, SHA-256, 크기, 실행 헤더와 `--version`을 검사한 뒤에만 설치 폴더를 만듭니다.

첫 설치의 신뢰 기준은 github.com의 HTTPS 연결입니다. 설치기가 자기 자신을 검증하므로 이 서명 확인은 다운로드 손상과 릴리스 자산의 불일치를 막지만, 배포 경로 전체가 변조된 경우를 독립적으로 증명하지는 않습니다. 그런 검증이 필요하면 아래 독립 검증을 사용하세요. 설치 후의 업데이트는 이미 설치된 실행기의 공개 키로 검증하므로 이 제약이 없습니다.

## 수동 설치

1. 빈 폴더에 [최신 릴리스](https://github.com/rhji0202/dev-cli/releases/latest)의 운영체제별 ZIP과 `SHA256SUMS`, `SHA256SUMS.sig`를 받습니다.
2. ZIP의 SHA-256을 `SHA256SUMS`의 해당 줄과 비교합니다.

   ```powershell
   (Get-FileHash -Algorithm SHA256 .\dev-cli-1.1.0-x86_64-pc-windows-msvc.zip).Hash.ToLower()
   ```

   ```sh
   shasum -a 256 dev-cli-1.1.0-aarch64-apple-darwin.zip
   ```

3. ZIP을 다른 폴더에 풀고 다운로드 폴더를 `--release`로 지정해 설치합니다. 상위 폴더는 미리 존재해야 하고 마지막 폴더는 새로 만듭니다. 사용자가 소유하고 다른 계정이 수정할 수 없는 로컬 경로를 사용하세요.

   ```powershell
   .\package\dev-install.exe --release . "$env:LOCALAPPDATA\dev-cli"
   & "$env:LOCALAPPDATA\dev-cli\dev.exe" --version
   ```

   ```sh
   xattr -dr com.apple.quarantine package
   ./package/dev-install --release . "$HOME/dev-cli"
   "$HOME/dev-cli/dev" --version
   ```

4. 설치 폴더를 PATH에 추가하면 `dev`로 사용할 수 있습니다. 기존 Cargo 설치가 있으면 PATH 우선순위를 확인하세요.

### 독립 검증 (선택)

설치기를 실행하기 전에 별도 도구로 서명을 확인하려면 신뢰하는 경로로 확보한 `release/public-key.hex`를 다운로드 폴더에 두고 Python `cryptography` 패키지로 확인합니다. 종료 코드 0이면 통과입니다.

```sh
python -c "from pathlib import Path as P; from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey as K; K.from_public_bytes(bytes.fromhex(P('public-key.hex').read_text().strip())).verify(bytes.fromhex(P('SHA256SUMS.sig').read_text().strip()),P('SHA256SUMS').read_bytes())"
```

## 업데이트

```sh
dev update                 # 서명된 최신 버전 확인
dev update apply           # 현재보다 높은 버전 검증·적용
dev update rollback        # 오프라인에서 직전 버전 복구, 자동 갱신 끄기
dev update auto on         # 다음 일반 명령부터 하루 한 번 백그라운드에서 적용
dev update auto off
```

1.1.0 설치기로 새로 설치하면 자동 갱신이 켜져 있고 첫 자동 확인은 설치 24시간 뒤입니다. 기존 설치의 자동 갱신 설정은 바뀌지 않습니다. 자동 갱신은 다운로드를 기다리지 않습니다. 자동 시도가 실패하면 현재 설치를 유지하고 24시간 뒤의 다음 명령에서 다시 시도합니다. 수동 확인은 언제나 가능합니다. 관리 잠금이 사용 중이면 다시 시도하세요.

실행기는 운영체제의 `curl`(Windows `%SystemRoot%\System32\curl.exe`, macOS `/usr/bin/curl`)로 github.com 고정 저장소의 최신 정식 태그에서 정해진 이름의 자산만 HTTPS로 받습니다. 실행기에 포함된 Ed25519 공개 키로 매니페스트 서명을 확인한 뒤 태그·버전·플랫폼·SHA-256·크기(최대 64 MiB)·실행 헤더와 `--version`을 검사합니다. 업데이트는 별도 파일을 준비하고 동기화한 뒤 설치 상태를 교체합니다. Windows에서도 기존 프로세스는 원래 파일을 계속 실행합니다. 중단된 다운로드는 활성 버전을 바꾸지 않습니다. 동일·구버전은 건너뜁니다. 롤백도 이전 파일의 해시와 실행 버전을 검사합니다.

업데이트는 앱 파일만 교체하고 설치 폴더의 실행기(`dev`, `dev.exe`)는 그대로 둡니다. 1.0.0으로 설치한 실행기는 계속 `gh`로 업데이트를 받습니다. `gh` 없이 업데이트하려면 설치 폴더를 지우거나 다른 `DEV_CLI_INSTALL_DIR`을 지정해 한 줄 설치를 다시 실행하세요. 설정은 설치 폴더 밖에 있어 그대로 유지됩니다.

설치 폴더와 운영체제의 `curl`은 신뢰 대상입니다. 사용자 자신이나 관리자가 설치 폴더를 변조하는 경우, 서명 키 탈취, 실행 후 응용 기능의 이상은 이 검증의 범위 밖입니다. 서명 키 교체와 설치기 자체 업그레이드는 새 공개 키를 독립적으로 확인하고 새 폴더에 재설치하세요. 설치 상태 JSON이 손상돼도 새 폴더 설치로 기존 프로젝트 설정을 다시 사용할 수 있습니다. 이전 앱 파일은 자동 삭제하지 않습니다.

## 배포 담당자

이 저장소의 Release 워크플로를 기본 브랜치에서 수동 실행해 세 네이티브 환경의 회귀·설치·업데이트를 확인하세요. 수동 실행은 서명하지 않습니다. 릴리스하려면 Cargo 버전과 일치하는 새 `v1.*`, `v2.*`, `v3.*` 또는 `v4.*` 태그를 푸시합니다. 세 작업이 통과하면 서명 작업이 저장소 ID를 확인하고 새 릴리스를 생성합니다. GitHub Actions 저장소 비밀 `DEV_RELEASE_SIGNING_SEED`에는 빌드의 공개 키와 짝을 이루는 Ed25519 32바이트 시드의 hex 값이 필요합니다. 태그 푸시로 시작된 서명 작업만 이 비밀을 읽습니다. 워크플로에는 pull request 트리거가 없어 포크의 PR은 이 워크플로를 실행하지 않습니다. 저장소와 워크플로 쓰기 권한, 태그 생성 권한을 신뢰하는 배포 담당자에게만 부여하세요.

로컬 검증은 `python scripts/update_smoke.py <target> <v0.9 실행파일> <현재 실행파일> <dev-install>`로 실행합니다. 테스트 키는 프로세스에서 생성합니다. `--local-source`와 별도 `--public-key`는 격리 설치를 만들 때만 함께 지정할 수 있습니다. 운영 설치에서 원격 주소나 공개 키를 명령 인자로 바꾸는 기능은 없습니다.
