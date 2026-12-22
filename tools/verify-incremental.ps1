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
$previousBssl=$env:BORING_BSSL_PATH
Push-Location -LiteralPath $repo
try {
    # Omit the SDK and wheel. Network dependencies are opt-in for core tests.
    & "$repo/src/verify.ps1" -Navigation -BuildDirectory $BuildDirectory -V8Root $V8Root -CTestName $CTestName
    if (!$SkipRust) {
        $targetDirectory="$BuildDirectory/rust"
        if ($RustPackage -contains 'pyv8c-core') {
            $targetDirectory="$BuildDirectory/python-target"
            & "$PSScriptRoot/prepare-transport.ps1" $targetDirectory
        }
        $argsRust=@('--locked','--offline','--release','--target-dir',$targetDirectory)
        foreach ($package in $RustPackage) { $argsRust += '-p',$package }
        if ($Clippy) {
            cargo clippy @argsRust --all-targets -- -D warnings
            if ($LASTEXITCODE) { throw 'Clippy failed' }
        }
        cargo test @argsRust
        if ($LASTEXITCODE) { throw 'Rust tests failed' }
    }
} finally {
    $env:BORING_BSSL_PATH=$previousBssl
    Pop-Location
}
