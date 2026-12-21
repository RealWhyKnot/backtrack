#!/usr/bin/env pwsh
#Requires -Version 7.6
[CmdletBinding()]
param(
    [string] $Version = '',
    [string] $DistRoot = '',
    [string] $NotesFile = '',
    [switch] $Publish
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Get-Sha256 {
    [CmdletBinding()]
    [OutputType([string])]
    param([Parameter(Mandatory = $true)][string] $Path)
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Write-Utf8 {
    [CmdletBinding()]
    [OutputType([void])]
    param(
        [Parameter(Mandatory = $true)][string] $Path,
        [Parameter(Mandatory = $true)][AllowEmptyString()][string[]] $Lines
    )
    [System.IO.File]::WriteAllLines($Path, $Lines, [System.Text.UTF8Encoding]::new($false))
}

function Write-Integrity {
    [CmdletBinding()]
    [OutputType([string])]
    param([Parameter(Mandatory = $true)][string] $Archive, [string] $Contents = '')
    $file = Get-Item -LiteralPath $Archive
    $lines = [System.Collections.Generic.List[string]]::new()
    $lines.Add("$(Get-Sha256 -Path $file.FullName)`t$($file.Length)`t$($file.Name)")
    if ($Contents) {
        $root = (Resolve-Path -LiteralPath $Contents).Path
        foreach ($item in Get-ChildItem -LiteralPath $root -Recurse -File | Sort-Object -Property FullName) {
            $name = $item.FullName.Substring($root.Length + 1).Replace('\', '/')
            $lines.Add("$(Get-Sha256 -Path $item.FullName)`t$($item.Length)`t$name")
        }
    }
    $manifest = [System.IO.Path]::ChangeExtension($file.FullName, $null).TrimEnd('.') + '.integrity.tsv'
    Write-Utf8 -Path $manifest -Lines $lines.ToArray()
    return $manifest
}

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (-not $Version) {
    $stampFile = Join-Path $repo 'version.txt'
    if (Test-Path -LiteralPath $stampFile) { $Version = [System.IO.File]::ReadAllText($stampFile).Trim() }
    if (-not $Version) { throw 'Pass -Version, or make a commit first so version.txt has a build version.' }
}
$Version = $Version -replace '^[vV]', ''
if ($Version -notmatch '^\d{4}\.\d{1,2}\.\d{1,2}\.\d+(-beta|-dev|-[0-9A-Fa-f]{4})?$') {
    $shapes = '2026.10.18.1, 2026.10.18.1-beta, 2026.10.18.1-dev or 2026.10.18.1-A1B2'
    throw "Version must look like $shapes (got $Version)"
}
if ($Version -match '-(beta|dev)$') { $Version = $Version.ToLowerInvariant() }
if ($Publish -and $Version -notmatch '^[^-]+(-beta)?$') { throw "$Version is a local build, so it's never published." }
$workflow = Join-Path $repo '.github/workflows/release.yml'
if ($Publish -and -not (Test-Path -LiteralPath $workflow -PathType Leaf)) {
    throw 'This checkout has no release workflow. Build locally without -Publish.'
}
$tag = "v$Version"

$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
if (-not $DistRoot) { $DistRoot = Join-Path $repo 'target\dist' }
$DistRoot = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($DistRoot)
$dist = Join-Path $DistRoot $Version
if (Test-Path -LiteralPath $dist) { Remove-Item -LiteralPath $dist -Recurse -Force }
$null = New-Item -ItemType Directory -Force -Path $dist

$env:BACKTRACK_VERSION = $Version
try {
    Push-Location -LiteralPath $repo
    & npm.cmd ci --ignore-scripts --no-audit --no-fund
    if ($LASTEXITCODE -ne 0) { throw "npm ci failed ($LASTEXITCODE)" }
    & cargo build --release --locked -p backtrack
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
    Remove-Item -Path Env:BACKTRACK_VERSION -ErrorAction SilentlyContinue
}

$exe = Join-Path $targetDir 'release\backtrack.exe'
$stamped = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
if ($stamped -ne $Version) { throw "$exe says it is $stamped, not $Version" }

$payload = Join-Path $dist 'payload'
$null = New-Item -ItemType Directory -Force -Path $payload
Copy-Item -LiteralPath $exe -Destination (Join-Path $payload 'backtrack.exe')
$icon = Join-Path $targetDir 'release\backtrack.ico'
$installer = @{
    Payload = $payload
    Version = $Version
    OutFile = Join-Path $dist "Backtrack-Setup-$Version.exe"
}
if (Test-Path -LiteralPath $icon) { $installer.Icon = $icon }
$setup = $installer.OutFile
& (Join-Path $repo 'installer\build.ps1') @installer
if ($LASTEXITCODE -ne 0) { throw "installer\build.ps1 failed ($LASTEXITCODE)" }
$setupManifest = Write-Integrity -Archive $setup

$portable = Join-Path $dist 'portable'
$null = New-Item -ItemType Directory -Force -Path $portable
Copy-Item -LiteralPath $exe -Destination (Join-Path $portable 'backtrack.exe')
Copy-Item -LiteralPath (Join-Path $repo 'LICENSE') -Destination (Join-Path $portable 'LICENSE.txt')
$null = New-Item -ItemType File -Force -Path (Join-Path $portable 'backtrack.portable')
$zip = Join-Path $dist "Backtrack-$Version-portable.zip"
$zipped = @(foreach ($name in @('backtrack.exe', 'backtrack.portable', 'LICENSE.txt')) { Join-Path $portable $name })
$archive = @{
    Path             = $zipped
    DestinationPath  = $zip
    CompressionLevel = 'Optimal'
}
Compress-Archive @archive
$zipManifest = Write-Integrity -Archive $zip -Contents $portable

$notes = Join-Path $dist 'notes.md'
$body = [System.Collections.Generic.List[string]]::new()
if ($NotesFile) {
    $fullNotes = (Resolve-Path -LiteralPath $NotesFile).Path
    $body.AddRange([string[]][System.IO.File]::ReadAllLines($fullNotes))
} else {
    $previous = @(git -C $repo tag --list 'v*' --merged HEAD --sort=-v:refname)
    if ($LASTEXITCODE -ne 0) { throw "git tag --list failed ($LASTEXITCODE)" }
    $range = if ($previous.Count -gt 0) { @("$($previous[0])..HEAD") } else { @('-n', '30') }
    $subjects = @(git -C $repo log --no-merges '--pretty=format:%s' @range)
    if ($LASTEXITCODE -ne 0) { throw "git log failed ($LASTEXITCODE)" }
    $body.Add('Changes:')
    $body.Add('')
    foreach ($subject in $subjects) { $body.Add("- $subject") }
}
$body.AddRange([string[]]@('', 'Checksums:', '', '| File | Size (MiB) | SHA-256 |', '| --- | --- | --- |'))
foreach ($file in @($setup, $zip)) {
    $item = Get-Item -LiteralPath $file
    $size = ($item.Length / 1048576).ToString('0.00', [System.Globalization.CultureInfo]::InvariantCulture)
    $body.Add("| ``$($item.Name)`` | $size | ``$(Get-Sha256 -Path $item.FullName)`` |")
}
Write-Utf8 -Path $notes -Lines $body.ToArray()

$assets = @($setup, $setupManifest, $zip, $zipManifest)
Write-Host "Built $Version in $dist"
foreach ($asset in $assets) { Write-Host "  $(Split-Path -Leaf $asset)" }

if ($Publish) {
    $dirty = git -C $repo status --porcelain
    if ($LASTEXITCODE -ne 0) { throw "git status failed ($LASTEXITCODE)" }
    if ($dirty) { throw 'The working tree has changes. Commit them before publishing.' }
    $existing = git -C $repo tag --list $tag
    if ($LASTEXITCODE -ne 0) { throw "git tag --list failed ($LASTEXITCODE)" }
    if ($existing) { throw "Tag $tag already exists." }
    git -C $repo tag $tag
    if ($LASTEXITCODE -ne 0) { throw "git tag failed ($LASTEXITCODE)" }
    git -C $repo push origin $tag
    if ($LASTEXITCODE -ne 0) {
        $code = $LASTEXITCODE
        $null = git -C $repo tag -d $tag
        if ($LASTEXITCODE -ne 0) {
            $hint = "Delete the local $tag tag with git tag -d $tag, then run this again."
            throw "git push failed ($code). $hint"
        }
        throw "git push failed ($code)"
    }
    Write-Host "Pushed $tag. The Release workflow builds and publishes the downloads."
}
exit 0
