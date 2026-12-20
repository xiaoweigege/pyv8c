param(
    [string]$PerlDirectory = 'D:/scoop/apps/git/current/usr/bin',
    [string]$LLVMDirectory = 'D:/soft/LLVM/bin',
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if ($LASTEXITCODE -ne 0 -or -not $installation) { throw 'MSVC x64 tools not found' }
$vcvars = Join-Path $installation 'VC/Auxiliary/Build/vcvars64.bat'
$lines = & $env:ComSpec /d /s /c "`"`"$vcvars`" >nul && set`""
if ($LASTEXITCODE -ne 0) { throw 'Cannot initialize MSVC environment' }
foreach ($line in $lines) {
    $separator = $line.IndexOf('=')
    if ($separator -gt 0) {
        [Environment]::SetEnvironmentVariable($line.Substring(0, $separator), $line.Substring($separator + 1), 'Process')
    }
}
# Append Perl, preserving MSVC link.exe ahead of Git's unrelated link utility.
$env:PATH += ";$PerlDirectory;$LLVMDirectory"
$env:LIBCLANG_PATH = $LLVMDirectory
$env:CARGO_TARGET_DIR = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../build-network/target'))
cargo build --locked --manifest-path "$PSScriptRoot/Cargo.toml"
if ($LASTEXITCODE -ne 0) { throw 'Network probe build failed' }

if ($Check) {
    cargo fmt --manifest-path "$PSScriptRoot/Cargo.toml" -- --check
    if ($LASTEXITCODE -ne 0) { throw 'Network probe formatting failed' }
    cargo clippy --locked --manifest-path "$PSScriptRoot/Cargo.toml" --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'Network probe Clippy failed' }
}
