param(
    [string]$RoadmapPath = (Join-Path $PSScriptRoot "..\ROADMAP.md"),
    [string]$OutputPath = (Join-Path $PSScriptRoot "..\tasks\roadmap-dashboard.md")
)

$agreed = [string][char]0x2705
$recorded = ([string][char]0xD83D) + [char]0xDCDD
$decision = [string][char]0x2753
$done = ([string][char]0x2714) + [char]0xFE0F
$rejected = [string][char]0x274C
$parked = ([string][char]0x2744) + [char]0xFE0F

$statusNames = @{}
$statusNames[$agreed] = "Agreed"
$statusNames[$recorded] = "Recorded"
$statusNames[$decision] = "Needs a decision"
$statusNames[$done] = "Done"
$statusNames[$rejected] = "Decided against"
$statusNames[$parked] = "Parked"

if (-not (Test-Path -LiteralPath $RoadmapPath)) {
    throw "Roadmap file not found: $RoadmapPath"
}

$roadmap = Get-Content -LiteralPath $RoadmapPath -Raw -Encoding UTF8
$marksPattern = (($statusNames.Keys | ForEach-Object { [regex]::Escape($_) }) -join "|")
$headingPattern = "(?m)^(?<level>#{2,6})\s+(?<mark>$marksPattern)\s+(?<title>.+?)\s*$"
$tasks = @()

$headingMatches = [regex]::Matches($roadmap, $headingPattern)
for ($index = 0; $index -lt $headingMatches.Count; $index++) {
    $match = $headingMatches[$index]
    $title = $match.Groups["title"].Value.Trim()
    if ($title -eq "Done") {
        continue
    }

    $mark = $match.Groups["mark"].Value
    $level = $match.Groups["level"].Value.Length

    if (($mark -eq $rejected -or $mark -eq $parked) -and $level -eq 2) {
        $sectionStart = $match.Index + $match.Length
        $sectionEnd = $roadmap.Length
        $nextSection = [regex]::Match($roadmap.Substring($sectionStart), '(?m)^##\s+')
        if ($nextSection.Success) {
            $sectionEnd = $sectionStart + $nextSection.Index
        }

        $sectionText = $roadmap.Substring($sectionStart, $sectionEnd - $sectionStart)
        $detailLines = @()
        foreach ($line in ($sectionText -split "`r?`n")) {
            if ($line.Trim() -eq "---") {
                continue
            }

            if ($line -match '^(-\s+)(.+?)\s*$') {
                $detailLines += $Matches[2].Trim()
                continue
            }

            if ($detailLines.Count -gt 0 -and $line.Trim()) {
                $detailLines[$detailLines.Count - 1] += " " + $line.Trim()
            }
        }

        foreach ($detail in $detailLines) {
            $tasks += [pscustomobject]@{
                Level = 3
                Task = $detail
                Mark = $mark
                Status = $statusNames[$mark]
            }
        }

        continue
    }

    $tasks += [pscustomobject]@{
        Level = $level
        Task = $title
        Mark = $mark
        Status = $statusNames[$mark]
    }
}

$counts = @{}
foreach ($status in $statusNames.Values) {
    $counts[$status] = @($tasks | Where-Object Status -eq $status).Count
}

$lines = @(
    "# Roadmap Dashboard"
    ""
    "> Generated from ``ROADMAP.md`` by ``scripts/update_roadmap.ps1``."
    ""
    "**Tasks:** $($tasks.Count)  "
    "**Agreed:** $($counts["Agreed"])  "
    "**Recorded:** $($counts["Recorded"])  "
    "**Needs a decision:** $($counts["Needs a decision"])  "
    "**Done:** $($counts["Done"])  "
    "**Decided against:** $($counts["Decided against"])  "
    "**Parked:** $($counts["Parked"])"
    ""
    "| Level | Task | Status | Mark |"
    "| --- | --- | --- | --- |"
)

foreach ($task in $tasks) {
    $indent = "".PadLeft(($task.Level - 2) * 2)
    $lines += "| $($task.Level) | $indent$($task.Task) | $($task.Status) | $($task.Mark) |"
}

$outputDirectory = Split-Path -Parent $OutputPath
if ($outputDirectory -and -not (Test-Path -LiteralPath $outputDirectory)) {
    New-Item -ItemType Directory -Path $outputDirectory -Force | Out-Null
}

Set-Content -LiteralPath $OutputPath -Value ($lines -join [Environment]::NewLine) -Encoding UTF8
Write-Output "Wrote $($tasks.Count) roadmap tasks to $OutputPath"