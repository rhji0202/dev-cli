#!/bin/sh
# dev-cli 설치: curl -fsSL https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.sh | sh
# 설치 위치는 DEV_CLI_INSTALL_DIR로 바꿀 수 있습니다 (기본값 ~/dev-cli).
set -eu

releases=https://github.com/rhji0202/dev-cli/releases
tmp=

fail() {
	printf 'dev-cli 설치 실패: %s\n' "$1" >&2
	exit 1
}
cleanup() {
	if [ -n "$tmp" ]; then rm -rf "$tmp"; fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

[ "$(uname -s)" = Darwin ] || fail "macOS 전용 스크립트입니다. Windows에서는 install.ps1을 사용하세요."
case $(uname -m) in
arm64) target=aarch64-apple-darwin ;;
x86_64)
	# Rosetta로 실행된 셸이면 Apple Silicon 패키지를 설치합니다.
	if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
		target=aarch64-apple-darwin
	else
		target=x86_64-apple-darwin
	fi
	;;
*) fail "지원하지 않는 CPU입니다: $(uname -m)" ;;
esac
[ -n "${HOME:-}" ] || fail "HOME이 설정되지 않았습니다."
prefix=${DEV_CLI_INSTALL_DIR:-$HOME/dev-cli}
case $prefix in
/*) ;;
*) prefix=$(pwd)/$prefix ;;
esac
prefix=${prefix%/}

fetch() {
	curl -q --proto =https --proto-redir =https --tlsv1.2 -fsSL "$1" -o "$2" ||
		fail "다운로드에 실패했습니다: $1. 네트워크 연결을 확인하세요."
}

if [ -f "$prefix/installation.json" ]; then
	echo "이미 설치돼 있습니다: $prefix"
	echo "dev update apply로 서명된 최신 버전을 확인합니다."
	"$prefix/dev" update apply ||
		fail "업데이트에 실패했습니다. 위 메시지를 확인한 뒤 dev update apply를 다시 실행하세요."
elif [ -e "$prefix" ]; then
	fail "설치 폴더가 이미 있지만 dev-cli 설치가 아닙니다: $prefix. 폴더를 확인하거나 DEV_CLI_INSTALL_DIR로 다른 위치를 지정하세요."
else
	tmp=$(mktemp -d "${TMPDIR:-/tmp}/dev-cli.XXXXXX") || fail "임시 폴더를 만들 수 없습니다."
	mkdir "$tmp/download" "$tmp/package"
	fetch "$releases/latest/download/SHA256SUMS" "$tmp/download/SHA256SUMS"
	fetch "$releases/latest/download/SHA256SUMS.sig" "$tmp/download/SHA256SUMS.sig"
	line=$(grep -E "^[0-9a-f]{64}  dev-cli-[0-9]+\.[0-9]+\.[0-9]+-$target\.zip\$" "$tmp/download/SHA256SUMS" | head -n 1) || true
	[ -n "$line" ] || fail "최신 릴리스에 $target 패키지가 없습니다."
	hash=${line%%  *}
	zip=${line#*  }
	version=${zip#dev-cli-}
	version=${version%-"$target".zip}
	case $version in
	0.* | 1.0.*) fail "이 설치 스크립트에는 1.1.0 이상 릴리스가 필요합니다. 최신 릴리스: $version" ;;
	esac
	echo "dev-cli $version 내려받는 중"
	fetch "$releases/download/v$version/$zip" "$tmp/download/$zip"
	# 부트스트랩: 서명 검증기는 ZIP 안에 있으므로 먼저 SHA256SUMS로 ZIP을 확인합니다.
	actual=$(shasum -a 256 "$tmp/download/$zip" | cut -d ' ' -f 1)
	[ "$actual" = "$hash" ] ||
		fail "$zip SHA-256이 SHA256SUMS와 다릅니다. 다운로드가 손상됐거나 변조됐을 수 있습니다."
	unzip -q "$tmp/download/$zip" -d "$tmp/package" || fail "ZIP 압축을 풀 수 없습니다."
	xattr -dr com.apple.quarantine "$tmp/package" 2>/dev/null || true
	chmod 700 "$tmp/package/dev-install"
	# 설치기는 내장 공개 키로 SHA256SUMS 서명과 ZIP 체크섬, 앱 매니페스트 서명을 검증한 뒤에만 설치합니다.
	"$tmp/package/dev-install" --release "$tmp/download" "$prefix" ||
		fail "서명 검증 또는 설치에 실패했습니다. 위 메시지를 확인하세요."
fi

case ${SHELL:-} in
*/zsh) rc=$HOME/.zshrc ;;
*/bash) rc=$HOME/.bash_profile ;;
*) rc=$HOME/.profile ;;
esac
entry="export PATH=\"$prefix:\$PATH\""
if [ -f "$rc" ] && grep -qxF "$entry" "$rc"; then
	:
else
	printf '\n# dev-cli\n%s\n' "$entry" >>"$rc" || fail "$rc에 PATH를 추가할 수 없습니다."
	echo "$rc에 PATH를 추가했습니다."
fi
case :$PATH: in
*":$prefix:"*) echo "완료. dev --version으로 확인하세요." ;;
*) echo "완료. 새 터미널을 열거나 다음을 실행한 뒤 dev --version으로 확인하세요: $entry" ;;
esac
echo "자동 업데이트는 켜져 있으며 dev update auto off로 끌 수 있습니다."
