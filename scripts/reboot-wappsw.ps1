[CmdletBinding()]
param(
    [ValidateSet('Restart', 'Stop', 'Start')]
    [string]$Action = 'Restart'
)

$ErrorActionPreference = 'Stop'
$taskName = 'wappsw'
$taskPath = '\'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run this script from an elevated PowerShell prompt.'
}

function Get-WappswTask {
    Get-ScheduledTask -TaskPath $taskPath | Where-Object TaskName -eq $taskName
}

function Wait-WappswTask([bool]$Running) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $task = Get-WappswTask
        if ($Running) {
            if ($task.State -eq 'Running') { return }
        } elseif ($task.State -notin 'Running', 'Queued') {
            return
        }
        Start-Sleep -Milliseconds 200
    } while ($timer.Elapsed.TotalSeconds -lt 10)
    throw "Timed out waiting for task '$taskName' (expected running: $Running, last state: $($task.State))."
}

$task = Get-WappswTask
if (-not $task -and $Action -ne 'Stop') {
    throw "Task '$taskName' is not registered. Run setup\install-task.ps1 first."
}

if ($Action -in 'Stop', 'Restart') {
    $wasRunning = $task.State -in 'Running', 'Queued'
    if ($wasRunning) {
        Stop-ScheduledTask -TaskName $taskName -TaskPath $taskPath | Out-Null
        Wait-WappswTask $false
    }

    # A portable copy in this account/session can still hold the singleton mutex.
    $sessionId = (Get-Process -Id $PID).SessionId
    $processes = Get-Process -Name wappsw -IncludeUserName -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $sessionId -and $_.UserName -eq $identity.Name }
    foreach ($process in $processes) {
        if ($process.HasExited) { continue }
        try {
            Stop-Process -InputObject $process -Force
        } catch {
            if (-not $process.HasExited) { throw }
        }
        if (-not $process.WaitForExit(5000)) {
            throw "Timed out waiting for wappsw process $($process.Id) to exit."
        }
    }
    if ($Action -eq 'Stop') { return $wasRunning }
}

Start-ScheduledTask -TaskName $taskName -TaskPath $taskPath | Out-Null
Wait-WappswTask $true
Write-Host "Task '$taskName' is running."
