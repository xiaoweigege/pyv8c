param(
    [string]$BuildDirectory='build/runtime',
    [string]$V8Root='build/v8-sdk/versions/15.4.68/v8',
    [string[]]$RustPackage=@('pyv8c-bindings','pyv8c-web','pyv8c-idl'),
    [string[]]$CTestName=@(),
    [switch]$SkipRust,
    [switch]$Clippy
)
$ErrorActionPreference='Stop'
$repo=Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $repo
try {
    # Deliberately omit the engine DLL, SDK, network and wheel on this path.
    & "$repo/src/verify.ps1" -Navigation -BuildDirectory $BuildDirectory -V8Root $V8Root -CTestName $CTestName
    if (!$SkipRust) {
        $argsRust=@('--locked','--offline','--release','--target-dir',"$BuildDirectory/rust")
        foreach ($package in $RustPackage) { $argsRust += '-p',$package }
        if ($Clippy) {
            cargo clippy @argsRust --all-targets -- -D warnings
            if ($LASTEXITCODE) { throw 'Clippy failed' }
        }
        cargo test @argsRust
        if ($LASTEXITCODE) { throw 'Rust tests failed' }
    }
} finally { Pop-Location }
