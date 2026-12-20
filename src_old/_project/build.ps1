param(
    [string]$V8Root,
    [string]$BuildDirectory,
    [ValidateRange(1, 20)][int]$Repeat = 5
)

$verify = Join-Path $PSScriptRoot 'tools/verify.ps1'
$arguments = @{ Repeat = $Repeat }
if ($PSBoundParameters.ContainsKey('V8Root')) { $arguments.V8Root = $V8Root }
if ($PSBoundParameters.ContainsKey('BuildDirectory')) { $arguments.BuildDirectory = $BuildDirectory }
& $verify @arguments
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
