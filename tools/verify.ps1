# Production SDK and installed C++ client check. No second V8 build.
param(
    [string]$BuildDirectory='build/runtime',
    [string]$V8Root='build/v8-sdk/versions/15.4.68/v8',
    [string]$CargoDirectory,
    [ValidateRange(1,20)][int]$Repeat=1
)
$ErrorActionPreference='Stop'
$rootPath=Split-Path -Parent $PSScriptRoot
if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    $where=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (!(Test-Path -LiteralPath $where)) { throw 'Visual Studio vswhere.exe was not found' }
    $install=& $where -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$install) { throw 'Missing MSVC x64' }
    $setup=Join-Path $install 'VC/Auxiliary/Build/vcvars64.bat'
    $lines=& $env:ComSpec /d /s /c ('"' + $setup + '" >nul && set')
    if ($LASTEXITCODE) { throw 'MSVC setup failed' }
    foreach ($line in $lines) {
        $at=$line.IndexOf('=')
        if ($at -gt 0) { [Environment]::SetEnvironmentVariable($line.Substring(0,$at),$line.Substring($at+1),'Process') }
    }
    if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) { throw 'MSVC environment did not expose cl.exe' }
}
# The cmake-rs build scripts use CMAKE_GENERATOR. Keep them on Ninja so the
# BoringSSL build avoids MSBuild FileTracker failures under the Windows runner.
$env:CMAKE_GENERATOR='Ninja'
Push-Location -LiteralPath $rootPath
try {
    & "$rootPath/src/verify.ps1" -Navigation -Sdk -CompileOnly -V8Root $V8Root -BuildDirectory $BuildDirectory
    $buildPath=(Resolve-Path $BuildDirectory).Path
    $sdkPath=Join-Path $buildPath 'sdk'
    if (!$CargoDirectory) { $CargoDirectory=Join-Path $buildPath 'python-target' }
    $env:PYV8C_RUNTIME_SDK=$sdkPath
    $env:CARGO_TARGET_DIR=[IO.Path]::GetFullPath($CargoDirectory,$rootPath)
    if (!$env:LIBCLANG_PATH) { $env:LIBCLANG_PATH=Split-Path -Parent (Get-Command clang.exe).Source }
    if (!(Get-Command perl.exe -ErrorAction SilentlyContinue)) {
        $gitRoot=Split-Path -Parent (Split-Path -Parent (Get-Command git.exe).Source)
        $env:PATH += [IO.Path]::PathSeparator + (Join-Path $gitRoot 'usr/bin')
    }
    cargo fmt --all --check
    if ($LASTEXITCODE) { throw 'Rust formatting failed' }
    $selection=@('--offline','--locked','--release','--workspace','--exclude','pyv8c-python')
    cargo clippy @selection --all-targets -- -D warnings
    if ($LASTEXITCODE) { throw 'Rust Clippy failed' }
    cargo test @selection
    if ($LASTEXITCODE) { throw 'Rust tests failed' }
    cargo build --offline --locked --release -p pyv8c-sdk
    if ($LASTEXITCODE) { throw 'Public SDK failed to link' }
    $release=Join-Path $env:CARGO_TARGET_DIR 'release'
    # The public SDK has a deliberately small header surface. The remaining
    # files in src/abi are engine-internal and depend on private ABI headers.
    $sdkHeaders=@('host_abi.h','resource_abi.h')
    $sdkInputs=@(Join-Path $release 'pyv8c_runtime.dll')
    foreach($header in $sdkHeaders) {
        $source=Join-Path $rootPath (Join-Path 'src/abi' $header)
        if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing public SDK header: $source" }
        $sdkInputs += $source
    }
    Copy-Item -LiteralPath $sdkInputs -Destination $sdkPath
    foreach($header in $sdkHeaders) {
        if (!(Test-Path -LiteralPath (Join-Path $sdkPath $header) -PathType Leaf)) {
            throw "Public SDK header was not installed: $header"
        }
    }
    Copy-Item -LiteralPath "$release/pyv8c_runtime.dll.lib" -Destination "$sdkPath/pyv8c_runtime.lib"
    $consumer=Join-Path $buildPath 'sdk-tests'
    cmake -S tests/sdk -B $consumer -G Ninja -DCMAKE_BUILD_TYPE=Release "-DSDK=$($sdkPath.Replace('\','/'))"
    if ($LASTEXITCODE) { throw 'SDK client configuration failed' }
    cmake --build $consumer
    if ($LASTEXITCODE) { throw 'SDK client build failed' }
    foreach($dir in $buildPath,$consumer) {
        ctest --test-dir $dir --output-on-failure --no-tests=error --repeat "until-fail:$Repeat"
        if ($LASTEXITCODE) { throw "Native tests failed: $dir" }
    }
    $artifacts=Get-ChildItem -LiteralPath $sdkPath -File | Get-FileHash -Algorithm SHA256
    @{passed=$true; repeat=$Repeat; hashes=$artifacts | Select-Object Path,Hash} |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$buildPath/verification.json" -Encoding utf8NoBOM
} finally { Pop-Location }
