#!/usr/bin/env pwsh
#Requires -Version 7.6
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet('Append', 'Promote', 'Notes')]
    [string]$Mode,

    [string]$Range,
    [string]$Version,
    [string]$Through,
    [switch]$ForVersion,
    [string]$Repo = $env:GITHUB_REPOSITORY,
    [string]$RepoRoot,
    [datetime]$NowUtc = ([datetime]::UtcNow)
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Read-TextUtf8 {
    [CmdletBinding()]
    [OutputType([string])]

    param([string]$Path)
    return [System.IO.File]::ReadAllText($Path, [System.Text.UTF8Encoding]::new($false))
}

function Write-TextUtf8 {
    [CmdletBinding()]
    [OutputType([void])]

    param([string]$Path, [string]$Content)
    [System.IO.File]::WriteAllText($Path, $Content, [System.Text.UTF8Encoding]::new($false))
}

function Get-CentralTimeZone {
    [CmdletBinding()]
    [OutputType([TimeZoneInfo])]
    param()

    foreach ($id in @('Central Standard Time', 'America/Chicago')) {
        try { return [System.TimeZoneInfo]::FindSystemTimeZoneById($id) }
        catch [TimeZoneNotFoundException], [InvalidTimeZoneException] { continue }
    }
    throw 'Could not resolve the America/Chicago release time zone.'
}

function Get-ReleaseDateStamp {
    [CmdletBinding()]
    [OutputType([string])]

    param([datetime]$NowUtc, [string]$Format)

    $utc = $NowUtc
    if ($utc.Kind -ne [System.DateTimeKind]::Utc) {
        $utc = $utc.ToUniversalTime()
    }
    $central = [System.TimeZoneInfo]::ConvertTimeFromUtc($utc, (Get-CentralTimeZone))
    return $central.ToString($Format, [System.Globalization.CultureInfo]::InvariantCulture)
}

function Remove-BuildStamp {
    [CmdletBinding()]
    [OutputType([string])]

    param([string]$Subject)
    return ($Subject -replace ' \(\d{4}\.\d+\.\d+\.\d+(-([A-Fa-f0-9]{4,8}|beta))?\)$', '').Trim()
}

function ConvertFrom-CommitSubject {
    [CmdletBinding()]
    [OutputType([hashtable])]

    param([string]$Sha, [string]$Subject, [string]$Body = '')

    $stripped = (Remove-BuildStamp -Subject $Subject) -replace '\s*\(#\d+\)$', ''
    if ([string]::IsNullOrWhiteSpace($stripped)) { return $null }

    if ($stripped -match '\[skip changelog\]') { return $null }

    if ($stripped -match '^Merge ') { return $null }

    $pattern = '^(?<type>feat|fix|perf|refactor|docs|build|ci|chore|test|revert)' +
    '(?:\((?<scope>[^)]+)\))?(?<bang>!)?:\s+(?<desc>.+)$'
    $subjectMatch = [regex]::Match($stripped, $pattern)
    if (-not $subjectMatch.Success) { return $null }

    $type = $subjectMatch.Groups['type'].Value
    $scope = $subjectMatch.Groups['scope'].Value
    $isBreaking = $subjectMatch.Groups['bang'].Success -or $Body -match '(?m)^BREAKING[ -]CHANGE:'
    $desc = $subjectMatch.Groups['desc'].Value

    if ($desc.Length -gt 0) {
        $desc = $desc.Substring(0, 1).ToUpper() + $desc.Substring(1)
    }

    $bucket = switch ($type) {
        'feat' { 'Added' }
        'fix' { 'Fixed' }
        'perf' { 'Changed' }
        'refactor' { 'Changed' }
        'revert' { 'Changed' }
        'chore' {
            if ($scope -and $scope -match '^deps') { 'Changed' } else { $null }
        }
        default { $null }
    }

    if ($isBreaking) { $bucket = 'Breaking' }
    if (-not $bucket) { return $null }

    $scopePrefix = if ($scope) { "**${scope}:** " } else { '' }
    $shortSha = $Sha.Substring(0, 7)
    $bullet = "- $scopePrefix$desc ($shortSha)"

    return @{ Bucket = $bucket; Bullet = $bullet }
}

function Find-UnreleasedSection {
    [CmdletBinding()]
    [OutputType([hashtable])]

    param([string]$Content)

    $lines = $Content -split "`n"
    $startIdx = -1
    for ($index = 0; $index -lt $lines.Length; $index++) {
        if ($lines[$index] -match '^##\s+Unreleased\s*$') {
            $startIdx = $index
            break
        }
    }
    if ($startIdx -lt 0) { return $null }

    $endIdx = $lines.Length
    for ($endIndex = $startIdx + 1; $endIndex -lt $lines.Length; $endIndex++) {
        if ($lines[$endIndex] -match '^---\s*$') {
            $endIdx = $endIndex
            break
        }
        if ($lines[$endIndex] -match '^##\s+') {
            $endIdx = $endIndex
            break
        }
    }

    return @{
        StartIdx = $startIdx
        EndIdx   = $endIdx
        Lines    = $lines
    }
}

function ConvertFrom-UnreleasedBody {
    [CmdletBinding()]
    [OutputType([System.Collections.Specialized.OrderedDictionary])]

    param([string[]]$BodyLines)

    $buckets = [ordered]@{}
    $current = $null
    foreach ($line in $BodyLines) {
        if ($line -match '^###\s+(?<name>.+?)\s*$') {
            $current = $matches['name']
            if (-not $buckets.Contains($current)) { $buckets[$current] = [Collections.Generic.List[string]]::new() }
            continue
        }
        if ($line -match '^\s*- ' -and $current) {
            $buckets[$current].Add($line)
        }
    }
    return $buckets
}

function ConvertTo-UnreleasedBody {
    [CmdletBinding()]
    [OutputType([object[]])]

    param([hashtable]$Buckets)

    if ($Buckets.Count -eq 0) {
        return @('', '_No notable changes yet._', '')
    }

    $out = [Collections.Generic.List[string]]::new()
    $out.Add('')
    $emitted = @{}
    foreach ($name in $BucketOrder) {
        if ($Buckets.Contains($name) -and $Buckets[$name].Count -gt 0) {
            $out.Add("### $name")
            $out.Add('')
            $out.AddRange([string[]]$Buckets[$name])
            $out.Add('')
            $emitted[$name] = $true
        }
    }
    foreach ($name in $Buckets.Keys) {
        if (-not $emitted.ContainsKey($name) -and $Buckets[$name].Count -gt 0) {
            $out.Add("### $name")
            $out.Add('')
            $out.AddRange([string[]]$Buckets[$name])
            $out.Add('')
        }
    }
    return $out.ToArray()
}

function Test-IsAncestor {
    [CmdletBinding()]
    [OutputType([bool])]

    param([string]$Sha, [string]$Ref)

    Push-Location -LiteralPath $RepoRoot
    try {
        & git merge-base --is-ancestor $Sha $Ref 2>$null
        $code = $LASTEXITCODE
    } finally {
        Pop-Location
    }
    if ($code -gt 1) { throw "git merge-base failed for $Sha and $Ref ($code)" }
    return $code -eq 0
}

function Update-OneFile {
    [CmdletBinding()]
    [OutputType([void])]

    param(
        [string]$Path,
        [hashtable]$NewBullets
    )

    $content = Read-TextUtf8 -Path $Path
    $section = Find-UnreleasedSection -Content $content
    if (-not $section) {
        throw "$Path is missing the '## Unreleased' section. Add a stub heading at the top before running the appender."
    }

    $bodyStart = $section.StartIdx + 1
    $bodyEnd = $section.EndIdx - 1
    $bodyLines = if ($bodyEnd -ge $bodyStart) { $section.Lines[$bodyStart..$bodyEnd] } else { @() }

    $existing = ConvertFrom-UnreleasedBody -BodyLines $bodyLines

    foreach ($bucket in $NewBullets.Keys) {
        if (-not $existing.Contains($bucket)) { $existing[$bucket] = [Collections.Generic.List[string]]::new() }
        foreach ($bullet in $NewBullets[$bucket]) {
            $sha = if ($bullet -match '\(([a-f0-9]{7})\)\s*$') { $matches[1] } else { $null }
            if ($sha) {
                $alreadyHas = $false
                foreach ($line in $existing[$bucket]) {
                    if ($line -match "\($sha\)") { $alreadyHas = $true; break }
                }
                if ($alreadyHas) { continue }
            }
            $existing[$bucket].Add($bullet)
        }
    }

    $rendered = ConvertTo-UnreleasedBody -Buckets $existing
    $before = if ($section.StartIdx -gt 0) { $section.Lines[0..($section.StartIdx)] } else { @($section.Lines[0]) }
    $after = if ($section.EndIdx -lt $section.Lines.Length) {
        $section.Lines[$section.EndIdx..($section.Lines.Length - 1)]
    } else { @() }

    $newLines = [Collections.Generic.List[string]]::new()
    $newLines.AddRange([string[]]@($before))
    $newLines.AddRange([string[]]@($rendered))
    $newLines.AddRange([string[]]@($after))

    $newContent = ($newLines -join "`n")
    Write-TextUtf8 -Path $Path -Content $newContent
}

if (-not $RepoRoot) {
    $RepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
}

$RootChangelog = Join-Path $RepoRoot 'CHANGELOG.md'

if (-not (Test-Path -LiteralPath $RootChangelog)) { throw "CHANGELOG.md not found at $RootChangelog" }

$BucketOrder = @('Breaking', 'Added', 'Changed', 'Fixed')

if ($Mode -eq 'Append') {
    if (-not $Range) { throw 'Append mode requires -Range (e.g. abc..def).' }

    Push-Location -LiteralPath $RepoRoot
    try {
        $log = & git log --first-parent --no-merges --format='%H%x1f%s%x1f%ae%x1f%b%x1e' $Range 2>$null
        if ($LASTEXITCODE -ne 0) {
            Write-Host "::warning::git log returned non-zero for range '$Range' -- treating as no commits."
            $global:LASTEXITCODE = 0
            return
        }
    } finally {
        Pop-Location
    }

    if (-not $log) {
        Write-Host "No commits in range $Range -- nothing to append."
        return
    }

    $newBullets = @{}
    $considered = 0
    $included = 0
    foreach ($record in (($log -join "`n") -split [char]0x1e)) {
        if ([string]::IsNullOrWhiteSpace($record)) { continue }
        $parts = $record.Trim() -split [char]0x1f
        if ($parts.Length -lt 3) { continue }
        $sha = $parts[0]; $subject = $parts[1]; $email = $parts[2]
        $body = if ($parts.Length -gt 3) { $parts[3] } else { '' }
        $considered++

        if ($email -match 'github-actions\[bot\]' -or $email -match 'noreply@github.com') { continue }

        $parsed = ConvertFrom-CommitSubject -Sha $sha -Subject $subject -Body $body
        if (-not $parsed) { continue }

        $bucket = $parsed.Bucket
        if (-not $newBullets.ContainsKey($bucket)) { $newBullets[$bucket] = [Collections.Generic.List[string]]::new() }
        $newBullets[$bucket].Add($parsed.Bullet)
        $included++
    }

    Write-Host "Considered $considered commit(s), included $included in changelog."

    if ($included -eq 0) {
        Write-Host 'Nothing user-visible in this push; CHANGELOG unchanged.'
        return
    }

    Update-OneFile -Path $RootChangelog -NewBullets $newBullets

    Write-Host "Appended $included entr(ies) to CHANGELOG.md."
    return
}

if ($Mode -eq 'Promote') {
    if (-not $Version) { throw 'Promote mode requires -Version (e.g. v2026.4.27.3).' }
    if (-not $Repo) { throw "Promote mode requires -Repo or `$env:GITHUB_REPOSITORY (e.g. owner/repo)." }

    $today = Get-ReleaseDateStamp -NowUtc $NowUtc -Format 'yyyy-MM-dd'
    $heading = "## [$Version](https://github.com/$Repo/releases/tag/$Version) - $today"

    $content = Read-TextUtf8 -Path $RootChangelog
    $releaseHeading = '(?m)^##\s+\[' + [regex]::Escape($Version) + '\]\('
    if ($content -match $releaseHeading) {
        Write-Host "CHANGELOG.md already has $Version."
        return
    }
    $section = Find-UnreleasedSection -Content $content
    if (-not $section) {
        throw "$RootChangelog is missing the '## Unreleased' section. Cannot promote."
    }

    $lines = $section.Lines
    $bodyStart = $section.StartIdx + 1
    $bodyEnd = $section.EndIdx - 1
    $bodyLines = if ($bodyEnd -ge $bodyStart) { $lines[$bodyStart..$bodyEnd] } else { @() }

    $pending = @{}
    if ($Through) {
        $released = @{}
        $buckets = ConvertFrom-UnreleasedBody -BodyLines $bodyLines
        foreach ($name in $buckets.Keys) {
            foreach ($bullet in $buckets[$name]) {
                $target = $released
                if ($bullet -match '\((?<sha>[a-f0-9]{7,40})\)\s*$' -and
                    -not (Test-IsAncestor -Sha $matches['sha'] -Ref $Through)) {
                    $target = $pending
                }
                if (-not $target.Contains($name)) { $target[$name] = [Collections.Generic.List[string]]::new() }
                $target[$name].Add($bullet)
            }
        }
        $bodyLines = if ($released.Count -gt 0) { ConvertTo-UnreleasedBody -Buckets $released } else { @() }
    }

    $hasReal = $false
    foreach ($bodyLine in $bodyLines) {
        if ($bodyLine -match '^\s*- ' -or $bodyLine -match '^###\s+') { $hasReal = $true; break }
    }
    if (-not $hasReal) {
        $bodyLines = @('', '_No user-visible changes in this release._', '')
    }

    $before = if ($section.StartIdx -gt 0) { $lines[0..($section.StartIdx - 1)] } else { @() }
    $after = if ($section.EndIdx -lt $lines.Length) { $lines[$section.EndIdx..($lines.Length - 1)] } else { @() }

    $newLines = [Collections.Generic.List[string]]::new()
    $newLines.AddRange([string[]]@($before))
    $newLines.Add('## Unreleased')
    $newLines.AddRange([string[]]@(ConvertTo-UnreleasedBody -Buckets $pending))
    $newLines.Add('---')
    $newLines.Add('')
    $newLines.AddRange([string[]]@($heading))
    $newLines.AddRange([string[]]@($bodyLines))
    $newLines.AddRange([string[]]@($after))

    Write-TextUtf8 -Path $RootChangelog -Content (($newLines -join "`n"))

    Write-Host "Promoted Unreleased -> $heading in CHANGELOG.md."
    return
}

if ($Mode -eq 'Notes') {
    $content = Read-TextUtf8 -Path $RootChangelog

    if ($ForVersion) {
        if (-not $Version) { throw 'Notes -ForVersion requires -Version.' }
        $escaped = [regex]::Escape($Version)
        $pattern = '(?ms)^##\s+\[' + $escaped + '\][^\n]*\n(.*?)(?=^---\s*$|^##\s+|\z)'
        $versionMatch = [regex]::Match($content, $pattern)
        if (-not $versionMatch.Success) {
            [Console]::Error.WriteLine("No section found for $Version in CHANGELOG.md.")
            exit 1
        }
        Write-Output $versionMatch.Groups[1].Value.Trim()
        return
    }

    $section = Find-UnreleasedSection -Content $content
    if (-not $section) { [Console]::Error.WriteLine("No '## Unreleased' section found."); exit 1 }
    $bodyStart = $section.StartIdx + 1
    $bodyEnd = $section.EndIdx - 1
    $bodyLines = if ($bodyEnd -ge $bodyStart) { $section.Lines[$bodyStart..$bodyEnd] } else { @() }
    Write-Output (($bodyLines -join "`n").Trim())
    return
}

exit 0
