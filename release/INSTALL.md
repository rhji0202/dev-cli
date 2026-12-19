# dev-cli 설치와 복구

비공개 저장소 `rhji0202/dev-cli`의 Contents 읽기 권한과 GitHub CLI가 필요합니다. Windows x64는 `x86_64-pc-windows-msvc`, Apple Silicon은 `aarch64-apple-darwin`, Intel Mac은 `x86_64-apple-darwin`을 선택하세요. Windows용 MSVC 실행 파일과 macOS용 Mach-O 파일에는 Authenticode나 Apple Developer ID 서명이 없습니다.

## 처음 설치

1. `gh auth status --hostname github.com`으로 계정을 확인합니다. 빈 다운로드 폴더에서 아래 예시의 대상 이름을 운영체제에 맞게 바꿉니다.

   ```sh
   gh release download v1.0.0 -R github.com/rhji0202/dev-cli -p "dev-cli-1.0.0-x86_64-pc-windows-msvc.zip" -p SHA256SUMS -p SHA256SUMS.sig
   ```

2. 신뢰하는 경로로 확보한 `release/public-key.hex`로 체크섬 목록의 서명을 먼저 검증합니다. Python 예시는 `cryptography` 패키지를 사용합니다. `public-key.hex`를 현재 폴더에 두고 실행하세요.

   ```sh
   python -c "from pathlib import Path as P; from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey as K; K.from_public_bytes(bytes.fromhex(P('public-key.hex').read_text().strip())).verify(bytes.fromhex(P('SHA256SUMS.sig').read_text().strip()),P('SHA256SUMS').read_bytes())"
   python -c "import hashlib,sys; from pathlib import Path as P; p,=P('.').glob('dev-cli-*.zip'); expected=dict(line.split('  ')[::-1] for line in P('SHA256SUMS').read_text().splitlines()); sys.exit(0 if hashlib.sha256(p.read_bytes()).hexdigest()==expected[p.name] else 'ZIP SHA-256 불일치')"
   ```

두 명령이 모두 종료 코드 0을 반환했을 때 다음 단계로 진행하세요.

3. 검증한 ZIP을 풀고 그 안의 설치기를 실행합니다. 상위 폴더는 미리 존재해야 하고 마지막 폴더는 새로 만듭니다. 사용자가 소유하고 다른 계정이 수정할 수 없는 로컬 경로를 사용하세요.

   ```powershell
   .\dev-install.exe "$env:LOCALAPPDATA\dev-cli"
   & "$env:LOCALAPPDATA\dev-cli\dev.exe" --version
   ```

   ```sh
   chmod +x ./dev-install
   ./dev-install "$HOME/dev-cli"
   "$HOME/dev-cli/dev" --version
   ```

4. 설치 폴더를 PATH에 추가하면 `dev`로 사용할 수 있습니다. 기존 Cargo 설치가 있으면 PATH 우선순위를 확인하세요. 설정은 기존 위치 또는 `DEV_CONFIG_DIR`에서 읽습니다.

## 업데이트

```sh
dev update                 # 서명된 최신 버전 확인
dev update apply           # 현재보다 높은 버전 검증·적용
dev update rollback        # 오프라인에서 직전 버전 복구, 자동 갱신 끄기
dev update auto on         # 다음 일반 명령부터 하루 한 번 백그라운드에서 적용
dev update auto off
```

일반 명령은 로컬 설치 상태를 읽습니다. 자동 갱신 기본값은 꺼짐이며, 켠 경우에도 다운로드를 기다리지 않습니다. 자동 시도가 실패하면 현재 설치를 유지하고 24시간 뒤의 다음 명령에서 다시 시도합니다. 수동 확인은 언제나 가능합니다. 관리 잠금이 사용 중이면 다시 시도하세요.

실행기는 고정된 github.com 저장소의 최신 정식 태그에서 정해진 이름의 자산만 받습니다. 실행기에 포함된 Ed25519 공개 키로 매니페스트 서명을 확인한 뒤 태그·버전·플랫폼·SHA-256·크기(최대 64 MiB)·실행 헤더와 `--version`을 검사합니다. 업데이트는 별도 파일을 준비하고 동기화한 뒤 설치 상태를 교체합니다. Windows에서도 기존 프로세스는 원래 파일을 계속 실행합니다. 중단된 다운로드는 활성 버전을 바꾸지 않습니다. 동일·구버전은 건너뜁니다. 롤백도 이전 파일의 해시와 실행 버전을 검사합니다.

설치 폴더와 PATH의 `gh`는 신뢰 대상입니다. 사용자 자신이나 관리자가 설치 폴더를 변조하는 경우, 서명 키 탈취, 실행 후 응용 기능의 이상은 이 검증의 범위 밖입니다. 서명 키 교체와 설치기 자체 업그레이드는 새 공개 키를 독립적으로 확인하고 새 폴더에 재설치하세요. 설치 상태 JSON이 손상돼도 새 폴더 설치로 기존 프로젝트 설정을 다시 사용할 수 있습니다. 이전 앱 파일은 자동 삭제하지 않습니다.

## 배포 담당자

이 저장소의 Release 워크플로를 기본 브랜치에서 수동 실행해 세 네이티브 환경의 회귀·설치·업데이트를 확인하세요. 릴리스하려면 Cargo 버전과 일치하는 새 `v1.*` 태그를 푸시합니다. 세 작업이 통과하면 서명 작업이 저장소 ID와 비공개 여부를 확인하고 새 릴리스를 생성합니다. GitHub Actions 저장소 비밀 `DEV_RELEASE_SIGNING_SEED`에는 빌드의 공개 키와 짝을 이루는 Ed25519 32바이트 시드의 hex 값이 필요합니다. 서명 작업만 이 비밀을 읽습니다. 저장소와 워크플로 쓰기 권한, 태그 생성 권한을 신뢰하는 배포 담당자에게만 부여하세요.

로컬 검증은 `python scripts/update_smoke.py <target> <v0.9 실행파일> <v1 실행파일> <dev-install>`로 실행합니다. 테스트 키는 프로세스에서 생성합니다. `--local-source`와 별도 `--public-key`는 격리 설치를 만들 때만 함께 지정할 수 있습니다. 운영 설치에서 원격 주소나 공개 키를 명령 인자로 바꾸는 기능은 없습니다.
