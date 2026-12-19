param(
    [string]$V8Root = (Join-Path (Split-Path -Parent $PSScriptRoot) 'build/v8-sdk/versions/15.4.68/v8'),
    [string]$BuildDirectory = (Join-Path (Split-Path -Parent $PSScriptRoot) 'build/verification'),
    [ValidateRange(1, 20)][int]$Repeat = 1
)

$ErrorActionPreference = 'Stop'

function Invoke-Checked {
    param([string]$Executable, [string[]]$Arguments)
    & $Executable @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Executable failed with exit code $LASTEXITCODE"
    }
}

$sdkRoot = (Resolve-Path -LiteralPath $V8Root).Path
$buildPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($BuildDirectory)
$sdkOut = Join-Path $sdkRoot 'out/pyv8-x64.release'
New-Item -ItemType Directory -Path $buildPath -Force | Out-Null
# Invalidate a previous success record before starting a new verification run.
[ordered]@{ schema = 1; tests_passed = $false; started_at = [DateTimeOffset]::Now.ToString('o') } |
    ConvertTo-Json | Set-Content -LiteralPath "$buildPath/verification.json" -Encoding utf8

if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    $vswherePath = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswherePath)) { throw 'Visual Studio vswhere.exe not found' }
    $installation = & $vswherePath -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or -not $installation) { throw 'Visual Studio x64 C++ tools not found' }
    $vcvarsPath = Join-Path $installation 'VC/Auxiliary/Build/vcvars64.bat'
    $environmentLines = & $env:ComSpec /d /s /c "`"`"$vcvarsPath`" >nul && set`""
    if ($LASTEXITCODE -ne 0) { throw 'Could not initialize the x64 compiler environment' }
    foreach ($line in $environmentLines) {
        $separator = $line.IndexOf('=')
        if ($separator -gt 0) {
            [Environment]::SetEnvironmentVariable($line.Substring(0, $separator), $line.Substring($separator + 1), 'Process')
        }
    }
}

# BoringSSL needs Perl and libclang. Keep the MSVC linker ahead of Git tools.
if (-not (Get-Command perl.exe -ErrorAction SilentlyContinue)) {
    $gitRoot = Split-Path -Parent (Split-Path -Parent (Get-Command git.exe).Source)
    $env:PATH += ";$gitRoot/usr/bin"
}
if (-not $env:LIBCLANG_PATH) { $env:LIBCLANG_PATH = Split-Path -Parent (Get-Command clang.exe).Source }
# vcvars may overwrite VSLANG; select the language after importing it.
# Consistent /showIncludes output is required for Ninja header dependencies.
$env:VSLANG = '1033'
# Chinese-only MSVC installations fall back to localized messages even with
# VSLANG=1033. Use UTF-8 so CMake and Ninja see the same prefix bytes.
Invoke-Checked "$env:SystemRoot/System32/chcp.com" @('65001')
$projectRoot = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $projectRoot
try {
    Invoke-Checked python.exe @('-c', 'from tools.check_layout import check_native_boundaries, check_abi_versions; check_native_boundaries(); check_abi_versions()')
    Invoke-Checked python.exe @('-m', 'tools.environment.verify')
} finally {
    Pop-Location
}
Invoke-Checked cargo @('fmt', '--all', '--manifest-path', "$projectRoot/Cargo.toml", '--', '--check')
Invoke-Checked cargo @('clippy', '--locked', '-p', 'pyv8c-idl', '-p', 'pyv8c-host-client', '--manifest-path', "$projectRoot/Cargo.toml", '--target-dir', "$buildPath/rust", '--all-targets', '--', '-D', 'warnings')
Invoke-Checked cargo @('clippy', '--locked', '-p', 'pyv8c-core', '--manifest-path', "$projectRoot/Cargo.toml", '--target-dir', "$buildPath/rust", '--all-targets', '--', '-D', 'warnings')
Invoke-Checked cargo @('clippy', '--locked', '-p', 'pyv8c-core', '--manifest-path', "$projectRoot/Cargo.toml", '--target-dir', "$buildPath/rust", '--all-targets', '--features', 'test-probes', '--', '-D', 'warnings')
Invoke-Checked cmake @('-S', $projectRoot, '-B', $buildPath, '-G', 'Ninja', '-DCMAKE_BUILD_TYPE=Release', '-DBUILD_TESTING=ON', "-DPython3_EXECUTABLE=$((Get-Command python.exe).Source)", "-DV8_ROOT=$sdkRoot")
Invoke-Checked cmake @('--build', $buildPath)
$headerDependencies = & ninja -C $buildPath -t deps
if ($LASTEXITCODE -ne 0 -or
    -not ($headerDependencies -match 'web_session\.h') -or
    -not ($headerDependencies -match 'v8_runtime\.h') -or
    -not ($headerDependencies -match 'lifecycle_abi\.h') -or
    -not ($headerDependencies -match 'operation_abi\.h') -or
    -not ($headerDependencies -match 'scheduler_abi\.h') -or
    -not ($headerDependencies -match 'resource_abi\.h') -or
    -not ($headerDependencies -match 'execution_abi\.h') -or
    -not ($headerDependencies -match 'v8_platform\.h')) {
    throw 'Ninja did not record native headers; reconfigure in a fresh BuildDirectory with UTF-8 compiler output'
}
$headerDependencies | Set-Content -LiteralPath "$buildPath/header-dependencies.txt" -Encoding utf8
Invoke-Checked cargo @('test', '--locked', '-p', 'pyv8c-core', '-p', 'pyv8c-idl', '--release', '--no-run', '--manifest-path', "$projectRoot/Cargo.toml", '--target-dir', "$buildPath/rust")
Invoke-Checked ctest @('--test-dir', $buildPath, '--output-on-failure', '--repeat', "until-fail:$Repeat", '--output-junit', "$buildPath/test-results.xml")

# Verify the shipping target separately: no test executable or probe exports.
$productionPath = Join-Path $buildPath 'production'
Invoke-Checked cmake @('-S', $projectRoot, '-B', $productionPath, '-G', 'Ninja', '-DCMAKE_BUILD_TYPE=Release', '-DBUILD_TESTING=OFF', "-DV8_ROOT=$sdkRoot", "-DPYV8C_SHARED_TEST_BUILD=$buildPath")
Invoke-Checked cmake @('--build', $productionPath)
$productionDll = Join-Path $productionPath 'pyv8c_runtime.dll'
$archive = Join-Path $productionPath 'runtime_core.lib'
$exports = & dumpbin /linkermember:1 $archive | Where-Object { $_ -match '\b(pyv8c_|nr_)' }
if ($exports -match '\bpyv8c_(group_|browser_sessions_|request_start)') { throw 'Obsolete Host control ABI' }
if ($LASTEXITCODE -ne 0) { throw 'Cannot inspect SDK archive' }
if ($exports -match '\bpyv8c_(test_|runtime_(counter_|add_i32|stats))') { throw 'Production archive contains probes' }
foreach ($symbol in @('nr_page_create', 'nr_evaluate', 'pyv8c_runtime_create', 'pyv8c_browser_create', 'pyv8c_operation_submit', 'pyv8c_dom_call', 'pyv8c_scheduler_abi_version', 'pyv8c_port_finish', 'pyv8c_waiter_take', 'pyv8c_runtime_run_one', 'pyv8c_websocket_start', 'pyv8c_websocket_send', 'pyv8c_websocket_close', 'pyv8c_resource_abi_version', 'pyv8c_resource_start', 'pyv8c_resource_provider_install', 'pyv8c_execution_abi_version', 'pyv8c_evaluation_prepare', 'pyv8c_evaluation_post', 'pyv8c_runtime_run_one_with_executor', 'pyv8c_runtime_wake_generation', 'pyv8c_execution_control_create', 'pyv8c_execution_request_close', 'pyv8c_execution_wake', 'pyv8c_execution_control_reason')) {
    if (-not ($exports -match "\b$symbol\b")) { throw "Missing production internal symbol: $symbol" }
}
if (Test-Path -LiteralPath (Join-Path $productionPath 'native_runtime.exe')) {
    throw 'Production build unexpectedly contains the integration test executable'
}
$exports | Set-Content -LiteralPath "$buildPath/production-exports.txt" -Encoding utf8
$hostDll = $productionDll
$hostExports = & dumpbin /exports $hostDll
if ($LASTEXITCODE -ne 0) { throw 'Cannot inspect Host DLL exports' }
if ($hostExports -match '^\s*\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+pyv8c_') { throw 'Private Rust symbols leaked into public SDK' }
$header = Get-Content -Raw -LiteralPath "$projectRoot/src/abi/host_abi.h"
$declared = [regex]::Matches($header, '\b(nr_\w+)\s*\(') | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique
$actual = [regex]::Matches(($hostExports -join "`n"), '\b(nr_\w+)\b') | ForEach-Object { $_.Value } | Sort-Object -Unique
$diff = Compare-Object $declared $actual
if ($diff) { throw "Host ABI mismatch: $($diff.InputObject -join ', ')" }
if (-not ($exports -match '\bpyv8c_waiter_subscribe\b')) { throw 'Missing waiter notification export' }
if (-not ($exports -match '\bpyv8c_http_configure\b')) { throw 'Missing HTTP provider export' }
$hostExports | Set-Content -LiteralPath "$buildPath/host-exports.txt" -Encoding utf8
if (-not ($exports -match '\bpyv8c_agent_abi_version\b') -or -not ($exports -match '\bpyv8c_agent_bind\b') -or -not ($exports -match '\bpyv8c_agent_access\b') -or -not ($exports -match '\bpyv8c_agent_release\b')) {
    throw 'Missing Agent exports'
}

$executablePath = Join-Path $buildPath 'native_runtime.exe'
foreach ($binary in @($executablePath, $hostDll)) {
    $dependencies = & dumpbin /dependents $binary
    if ($LASTEXITCODE -ne 0) { throw "Cannot inspect dependencies: $binary" }
    if ($dependencies -match '(?i)python\S*\.dll|pyv8c_core\.dll|\.pyd\b') { throw "Unexpected Python dependency: $binary" }
    $dependencies | Set-Content -LiteralPath "$binary.dependencies.txt" -Encoding utf8
}

$hashes = [ordered]@{}
foreach ($path in @(
    (Join-Path $sdkOut 'obj/v8_monolith.lib'),
    (Join-Path $sdkOut 'icudtl.dat'),
    (Join-Path $sdkOut 'args.gn'),
    (Join-Path $sdkOut 'obj/mksnapshot.ninja'),
    (Join-Path $sdkRoot 'include/v8-version.h'),
    $executablePath,
    $hostDll,
    (Join-Path $projectRoot 'idls/default.txt'),
    (Join-Path $projectRoot 'Cargo.lock')
) + (Get-ChildItem -LiteralPath (Join-Path $projectRoot 'idls') -File -Filter '*.zip').FullName + (Get-ChildItem -LiteralPath (Join-Path $projectRoot 'envs') -File -Filter '*.json').FullName) {
    $hashes[$path] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
}

[ordered]@{
    schema = 1
    completed_at = [DateTimeOffset]::Now.ToString('o')
    v8_root = $sdkRoot
    v8_version_header = (Get-Content -LiteralPath (Join-Path $sdkRoot 'include/v8-version.h') | Where-Object { $_ -match '^#define V8_(MAJOR_VERSION|MINOR_VERSION|BUILD_NUMBER|PATCH_LEVEL)' })
    gn_args = Get-Content -LiteralPath (Join-Path $sdkOut 'args.gn') -Raw
    rustc = (& rustc --version)
    cargo = (& cargo --version)
    cmake = (& cmake --version | Select-Object -First 1)
    compiler = (Get-Command cl.exe).Source
    repeat = $Repeat
    tests_passed = $true
    header_dependencies_verified = $true
    python_dependencies_found = $false
    production_probes_absent = $true
    production_library = $productionDll
    hashes = $hashes
    results = "$buildPath/test-results.xml"
} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath "$buildPath/verification.json" -Encoding utf8

Write-Output "Independent native runtime verified: $buildPath/verification.json"
