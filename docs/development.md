# 소스 빌드와 테스트

Rust stable과 Cargo, Git을 준비하세요. Windows MSVC에서는 Visual Studio Build Tools의 C++ 빌드 도구, macOS에서는 Xcode Command Line Tools가 필요합니다.

저장소 루트에서 릴리스 바이너리를 빌드합니다.

```sh
cargo build --release --locked
```

Windows에서는 `.\target\release\dev.exe --help`, macOS에서는 `./target/release/dev --help`로 확인하세요.

## 변경 사항 검증

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --release --locked
```

Node와 npm을 준비하면 `cargo test --release --locked -- --include-ignored`로 개발 서버 테스트와 1분 넘게 걸리는 Git 테스트까지 실행할 수 있습니다. 릴리스 자산 생성과 서명 절차는 [배포 담당자 안내](../release/INSTALL.md#배포-담당자)를 참고하세요.
