param(
    [string]$BuildDirectory='build/runtime',
    [string]$V8Root='build/v8-sdk/versions/15.4.68/v8',
    [switch]$Navigation,
    [switch]$Sdk,
    [string[]]$CTestName=@(),
    [switch]$CompileOnly
)
$ErrorActionPreference='Stop'
if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    $where = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
    $install = & $where -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$install) { throw 'Missing MSVC x64' }
    $setup = Join-Path $install 'VC/Auxiliary/Build/vcvars64.bat'
    $lines = & $env:ComSpec /d /s /c ('"' + $setup + '" >nul && set')
    if ($LASTEXITCODE) { throw 'MSVC setup failed' }
    foreach ($line in $lines) {
        $at = $line.IndexOf('=')
        if ($at -gt 0) { [Environment]::SetEnvironmentVariable($line.Substring(0,$at),$line.Substring($at+1),'Process') }
    }
}
$env:VSLANG='1033'
& "$env:SystemRoot/System32/chcp.com" 65001 | Out-Null
$root = (Resolve-Path $V8Root).Path
function Get-SourceManifest {
    $dirs = 'abi','cmake','cpp','rust','tests'
    $files = foreach ($dir in $dirs) {
        Get-ChildItem -Path (Join-Path $PSScriptRoot $dir) -File -Recurse |
            Where-Object { $_.Extension -ne '.pyc' -and $_.FullName -notmatch '[\/]__pycache__[\/]' }
    }
    $files += Get-Item @(
        "$PSScriptRoot/CMakeLists.txt",
        "$PSScriptRoot/verify.ps1",
        "$PSScriptRoot/../Cargo.toml",
        "$PSScriptRoot/../Cargo.lock",
        "$PSScriptRoot/../rust-toolchain.toml",
        "$PSScriptRoot/../CMakeLists.txt",
        "$PSScriptRoot/../tools/isolate_std.cmake",
        "$PSScriptRoot/../pyproject.toml"
    )
    $files += Get-Item @(
        "$PSScriptRoot/../envs/145.0.7632.162.json",
        "$PSScriptRoot/../envs/154.0.8030.0.json",
        "$PSScriptRoot/../idls/default.txt",
        "$PSScriptRoot/../idls/145.0.7632.162.zip",
        "$PSScriptRoot/../idls/154.0.8030.0.zip"
    )
    foreach ($file in $files | Sort-Object FullName) {
        $path = [IO.Path]::GetRelativePath($PSScriptRoot,$file.FullName).Replace('\','/')
        $hash = (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()
        "$hash $path"
    }
}
if ($Sdk) { $manifest=Get-SourceManifest }
cmake -S $PSScriptRoot -B $BuildDirectory -G Ninja -DCMAKE_BUILD_TYPE=Release "-DV8_ROOT=$root" "-DPYV8C_NAVIGATION=$($Navigation.IsPresent)"
if ($LASTEXITCODE) { throw 'Configure failed' }
$targets = @('pyv8c_bindings','realm_test')
$targets += 'bindings_test'
if ($Sdk) { $targets += 'pyv8c_engine' }
cmake --build $BuildDirectory --target @targets
if ($LASTEXITCODE) { throw "Compile failed: $targets" }
if ($Sdk) {
    if (Compare-Object $manifest (Get-SourceManifest)) { throw 'Native sources changed during compilation' }
    $manifest | Set-Content -LiteralPath "$BuildDirectory/sdk/source.sha256" -Encoding utf8NoBOM
    $feature = if ($Navigation) { 'navigation' } else { 'standalone' }
    Set-Content -LiteralPath "$BuildDirectory/sdk/feature.txt" -Value $feature -Encoding ascii
}
if (!$CompileOnly) {
    $filters=@()
    if ($CTestName) { $filters=@('-R',($CTestName -join '|')) }
    ctest --test-dir $BuildDirectory --output-on-failure --no-tests=error @filters
    if ($LASTEXITCODE) { throw 'Native tests failed' }
}
