# Share the locked native libraries between targeted tests, SDK and wheel builds.
param([Parameter(Mandatory)][string]$TargetDirectory)
$ErrorActionPreference='Stop'
$env:CMAKE_GENERATOR='Ninja'
if (!$env:LIBCLANG_PATH) { $env:LIBCLANG_PATH=Split-Path -Parent (Get-Command clang.exe).Source }
if (!(Get-Command perl.exe -ErrorAction SilentlyContinue)) {
    $gitRoot=Split-Path -Parent (Split-Path -Parent (Get-Command git.exe).Source)
    $env:PATH += [IO.Path]::PathSeparator + (Join-Path $gitRoot 'usr/bin')
}
$bssl = & python "$PSScriptRoot/boringssl.py" $TargetDirectory
if ($LASTEXITCODE) { throw 'BoringSSL preparation failed' }
$env:BORING_BSSL_PATH = $bssl
