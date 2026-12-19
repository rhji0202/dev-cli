# dev-cli 설치: irm https://raw.githubusercontent.com/rhji0202/dev-cli/main/install.ps1 | iex
# 설치 위치는 DEV_CLI_INSTALL_DIR로 바꿀 수 있습니다 (기본값 %LOCALAPPDATA%\dev-cli).
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $Releases = 'https://github.com/rhji0202/dev-cli/releases'
    $Target = 'x86_64-pc-windows-msvc'
    $Temp = $null
    try {
        if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -and $env:PROCESSOR_ARCHITEW6432 -ne 'AMD64') {
            throw 'Windows x64만 지원합니다.'
        }
        $Prefix = $env:DEV_CLI_INSTALL_DIR
        if (-not $Prefix) { $Prefix = Join-Path $env:LOCALAPPDATA 'dev-cli' }
        $Prefix = [IO.Path]::GetFullPath($Prefix).TrimEnd('\')
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

        if (Test-Path -LiteralPath (Join-Path $Prefix 'installation.json')) {
            Write-Host "이미 설치돼 있습니다: $Prefix"
            Write-Host 'dev update apply로 서명된 최신 버전을 확인합니다.'
            & (Join-Path $Prefix 'dev.exe') update apply
            if ($LASTEXITCODE -ne 0) { throw '업데이트에 실패했습니다. 위 메시지를 확인한 뒤 dev update apply를 다시 실행하세요.' }
        } elseif (Test-Path -LiteralPath $Prefix) {
            throw "설치 폴더가 이미 있지만 dev-cli 설치가 아닙니다: $Prefix. 폴더를 확인하거나 DEV_CLI_INSTALL_DIR로 다른 위치를 지정하세요."
        } else {
            $Temp = Join-Path ([IO.Path]::GetTempPath()) ('dev-cli-' + [Guid]::NewGuid().ToString('N'))
            $Download = Join-Path $Temp 'download'
            $Package = Join-Path $Temp 'package'
            New-Item -ItemType Directory -Path $Download, $Package | Out-Null
            function Get-Asset($Url, $Name) {
                try {
                    Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile (Join-Path $Download $Name)
                } catch {
                    throw "다운로드에 실패했습니다: $Url. 네트워크 연결을 확인하세요. ($($_.Exception.Message))"
                }
            }
            Get-Asset "$Releases/latest/download/SHA256SUMS" 'SHA256SUMS'
            Get-Asset "$Releases/latest/download/SHA256SUMS.sig" 'SHA256SUMS.sig'
            $Pattern = '^([0-9a-f]{64})  (dev-cli-(\d+\.\d+\.\d+)-' + $Target + '\.zip)$'
            $Line = Get-Content -LiteralPath (Join-Path $Download 'SHA256SUMS') | Where-Object { $_ -cmatch $Pattern } | Select-Object -First 1
            if (-not $Line) { throw "최신 릴리스에 $Target 패키지가 없습니다." }
            $null = $Line -cmatch $Pattern
            $Hash, $Zip, $Version = $Matches[1], $Matches[2], $Matches[3]
            if ([version]$Version -lt [version]'1.1.0') { throw "이 설치 스크립트에는 1.1.0 이상 릴리스가 필요합니다. 최신 릴리스: $Version" }
            Write-Host "dev-cli $Version 내려받는 중"
            Get-Asset "$Releases/download/v$Version/$Zip" $Zip
            # 부트스트랩: 서명 검증기는 ZIP 안에 있으므로 먼저 SHA256SUMS로 ZIP을 확인합니다.
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $Download $Zip)).Hash.ToLowerInvariant() -ne $Hash) {
                throw "$Zip SHA-256이 SHA256SUMS와 다릅니다. 다운로드가 손상됐거나 변조됐을 수 있습니다."
            }
            Expand-Archive -LiteralPath (Join-Path $Download $Zip) -DestinationPath $Package
            # 설치기는 내장 공개 키로 SHA256SUMS 서명과 ZIP 체크섬, 앱 매니페스트 서명을 검증한 뒤에만 설치합니다.
            & (Join-Path $Package 'dev-install.exe') --release $Download $Prefix
            if ($LASTEXITCODE -ne 0) { throw '서명 검증 또는 설치에 실패했습니다. 위 메시지를 확인하세요.' }
        }

        $Key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        try {
            $Path = [string]$Key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
            $Entries = @($Path -split ';' | Where-Object { $_ })
            if (-not ($Entries | Where-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') -eq $Prefix })) {
                $Key.SetValue('Path', (@($Prefix) + $Entries) -join ';', [Microsoft.Win32.RegistryValueKind]::ExpandString)
                # 새 터미널이 바뀐 PATH를 읽도록 WM_SETTINGCHANGE를 보냅니다 (없는 변수 삭제는 알림만 발생).
                [Environment]::SetEnvironmentVariable('DEV_CLI_INSTALL_NOTIFY', $null, 'User')
                Write-Host "사용자 PATH에 추가했습니다: $Prefix"
            }
        } finally {
            $Key.Close()
        }
        if (-not (($env:Path -split ';') | Where-Object { $_.TrimEnd('\') -eq $Prefix })) { $env:Path = "$Prefix;$env:Path" }
        $Found = Get-Command dev -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($Found -and (Split-Path -Parent $Found.Source).TrimEnd('\') -ne $Prefix) {
            Write-Warning "PATH에서 다른 dev가 먼저 실행됩니다: $($Found.Source)"
        }
        Write-Host '완료. dev --version으로 확인하세요. 자동 업데이트는 켜져 있으며 dev update auto off로 끌 수 있습니다.'
    } catch {
        Write-Host "dev-cli 설치 실패: $($_.Exception.Message)" -ForegroundColor Red
    } finally {
        if ($Temp -and (Test-Path -LiteralPath $Temp)) { Remove-Item -LiteralPath $Temp -Recurse -Force -ErrorAction SilentlyContinue }
    }
}
