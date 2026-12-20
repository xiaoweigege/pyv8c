param(
    [string]$BuildDirectory='build/runtime',
    [string]$V8Root='build/v8-sdk/versions/15.4.68/v8',
    [ValidateRange(1,20)][int]$Repeat=1,
    [string]$Python='build/visit315/Scripts/python.exe',
    [string]$FreeThreaded='build/visit315t/Scripts/python.exe',
    [switch]$Wheel
)
$ErrorActionPreference='Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    & tools/verify.ps1 -V8Root $V8Root -BuildDirectory $BuildDirectory -Repeat $Repeat
    if ($Wheel) {
        & $Python tools/build_python.py --sdk "$BuildDirectory/sdk" --build $BuildDirectory --verify-python $Python --verify-python $FreeThreaded
        if ($LASTEXITCODE) { throw 'Wheel build or verification failed' }
    }
} finally { Pop-Location }
