param(
    [string]$BuildDirectory = (Join-Path (Split-Path -Parent $PSScriptRoot) 'build/verification'),
    [string[]]$RustPackage = @('pyv8c-core'),
    [string[]]$CTestName = @(),
    [switch]$SkipRust,
    [switch]$Clippy
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$buildPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($BuildDirectory)
$rustTarget = Join-Path $buildPath 'rust'
$sdk = Join-Path $buildPath 'production'
$previousSdk = $env:PYV8C_RUNTIME_SDK

if (-not (Test-Path -LiteralPath (Join-Path $buildPath 'CMakeCache.txt'))) {
    throw "增量验证目录尚未初始化：$buildPath。先对该目录运行 tools/verify.ps1 一次。"
}
if (-not (Test-Path -LiteralPath (Join-Path $sdk 'pyv8c_runtime.lib'))) {
    throw "缺少已验证的 Host SDK：$sdk。先对该目录运行 tools/verify.ps1。"
}

Push-Location -LiteralPath $projectRoot
try {
    if (-not $env:LIBCLANG_PATH) {
        $clang = Get-Command clang.exe -ErrorAction Stop
        $env:LIBCLANG_PATH = Split-Path -Parent $clang.Source
    }
    if (-not (Get-Command perl.exe -ErrorAction SilentlyContinue)) {
        $git = Get-Command git.exe -ErrorAction Stop
        $gitRoot = Split-Path -Parent (Split-Path -Parent $git.Source)
        $env:PATH += ";$gitRoot/usr/bin"
    }
    & cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { throw 'cargo fmt failed' }

    $env:PYV8C_RUNTIME_SDK = $sdk
    if (-not $SkipRust) {
        foreach ($package in $RustPackage) {
            Write-Host "增量 Rust 测试：$package"
            if ($Clippy) {
                & cargo clippy --locked --manifest-path "$projectRoot/Cargo.toml" --target-dir $rustTarget --all-targets -p $package -- -D warnings
                if ($LASTEXITCODE -ne 0) { throw "cargo clippy failed: $package" }
            }
            # verify.ps1 的边界测试已经在同一 target-dir 生成 release 产物；
            # 这里继续使用 release，避免日常增量验证另编译一套 debug 依赖。
            # Match CTest's rust_boundary_tests command exactly: the native
            # library may use test-probes, but Rust unit tests use the default
            # feature set and therefore share this host release cache.
            & cargo test --locked --release --manifest-path "$projectRoot/Cargo.toml" --target-dir $rustTarget -p $package
            if ($LASTEXITCODE -ne 0) { throw "cargo test failed: $package" }
        }
    }

    if ($CTestName.Count -gt 0) {
        $nativeTargets = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $knownTests = @{
            host_queue = 'host_queue_tests'
            runtime_websocket = 'native_runtime'
            runtime_http = 'native_runtime'
            embedded_v8_calls_rust = 'native_runtime'
            missing_icu_fails_cleanly = 'native_runtime'
        }
        foreach ($name in $CTestName) {
            if ($name -eq 'rust_boundary_tests') { continue }
            if (-not $knownTests.ContainsKey($name)) { throw "Unknown CTest name: $name" }
            [void]$nativeTargets.Add($knownTests[$name])
        }
        if ($nativeTargets.Count -gt 0 -and -not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
            $vswherePath = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
            if (-not (Test-Path -LiteralPath $vswherePath)) { throw 'Visual Studio vswhere.exe not found' }
            $installation = & $vswherePath -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
            if ($LASTEXITCODE -ne 0 -or -not $installation) { throw 'Visual Studio x64 C++ tools not found' }
            $vcvarsPath = Join-Path $installation 'VC/Auxiliary/Build/vcvars64.bat'
            $environmentLines = & $env:ComSpec /d /s /c ('"' + $vcvarsPath + '" >nul && set')
            if ($LASTEXITCODE -ne 0) { throw 'Could not initialize the x64 compiler environment' }
            foreach ($line in $environmentLines) {
                $separator = $line.IndexOf('=')
                if ($separator -gt 0) {
                    [Environment]::SetEnvironmentVariable($line.Substring(0, $separator), $line.Substring($separator + 1), 'Process')
                }
            }
        }
        foreach ($target in $nativeTargets) {
            Write-Host "增量 C++ 构建：$target"
            & cmake --build $buildPath --target $target
            if ($LASTEXITCODE -ne 0) { throw "incremental CMake build failed: $target" }
        }
        foreach ($name in $CTestName) {
            Write-Host "定向 CTest：$name"
            & ctest --test-dir $buildPath --output-on-failure -R "^$([regex]::Escape($name))$"
            if ($LASTEXITCODE -ne 0) { throw "CTest failed: $name" }
        }
    }
} finally {
    if ($null -eq $previousSdk) {
        Remove-Item Env:\PYV8C_RUNTIME_SDK -ErrorAction SilentlyContinue
    } else {
        $env:PYV8C_RUNTIME_SDK = $previousSdk
    }
    Pop-Location
}
