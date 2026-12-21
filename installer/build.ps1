#!/usr/bin/env pwsh
#Requires -Version 7.6
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string] $Payload,
    [Parameter(Mandatory = $true)][string] $Version,
    [Parameter(Mandatory = $true)][string] $OutFile,
    [string] $Icon = '',
    [string] $MakeNsis = (Join-Path -Path ${env:ProgramFiles(x86)} -ChildPath 'NSIS\makensis.exe')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$payloadDir = (Resolve-Path -LiteralPath $Payload).Path.TrimEnd('\', '/')
if (-not (Test-Path -LiteralPath (Join-Path $payloadDir 'backtrack.exe'))) { throw "$payloadDir has no backtrack.exe" }
if (-not (Test-Path -LiteralPath $MakeNsis)) {
    throw "makensis not found at $MakeNsis (install NSIS 3 from https://nsis.sourceforge.io)"
}
$license = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\LICENSE')).Path

$parts = @(foreach ($part in ($Version -split '[^0-9]+')) {
        if ($part -ne '') { [string][Math]::Min([int64]$part, 65535) }
    })
$numbers = @(foreach ($index in 0..3) { if ($index -lt $parts.Count) { $parts[$index] } else { '0' } })
$out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutFile)
$null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $out)

if (-not $Icon) {
    $candidate = Join-Path $payloadDir 'backtrack.ico'
    if (Test-Path -LiteralPath $candidate) { $Icon = $candidate }
}
$defines = [System.Collections.Generic.List[string]]::new()
$defines.Add("/DVERSION=$Version")
$defines.Add("/DVIVERSION=$($numbers -join '.')")
$defines.Add("/DPAYLOAD=$payloadDir")
$defines.Add("/DOUTFILE=$out")
$defines.Add("/DLICENSEFILE=$license")
if ($Icon) { $defines.Add("/DICON=$((Resolve-Path -LiteralPath $Icon).Path)") }

& $MakeNsis /V2 /WX @defines (Join-Path $PSScriptRoot 'installer.nsi')
if ($LASTEXITCODE -ne 0) { throw "makensis failed ($LASTEXITCODE)" }
Write-Host "Built $out"
exit 0
