<#
Installs or updates wappsw.exe, registers its elevated logon task, and starts it.

Why elevated: the app's global keyboard hook (WH_KEYBOARD_LL) can't see
keystrokes sent to a higher-integrity (elevated) window unless wappsw
itself is also elevated -- otherwise the hotkey silently stops working
whenever an elevated window (e.g. an elevated terminal) has focus.

Why Task Scheduler instead of the Startup folder: a scheduled task created
this way by an admin user launches elevated at logon WITHOUT a UAC prompt
every time, which a Startup-folder shortcut cannot do.

Run this script from an elevated PowerShell prompt:
    powershell -ExecutionPolicy Bypass -File setup\install-task.ps1
#>

[CmdletBinding()]
param([string]$Exe)

$ErrorActionPreference = "Stop"

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principalCheck = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principalCheck.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "Run this script from an elevated PowerShell prompt."
}

if (-not $Exe) {
    $root = (Resolve-Path (Join-Path $PSScriptRoot '..')).ProviderPath
    $bundled = Join-Path $root 'wappsw.exe'
    if (Test-Path -LiteralPath $bundled -PathType Leaf) {
        $Exe = $bundled
    } else {
        $targetDir = $env:CARGO_TARGET_DIR
        if (-not $targetDir) { $targetDir = Join-Path $root 'target' }
        $nativeArch = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture
        $target = switch ($nativeArch) {
            'X64' { 'x86_64-pc-windows-msvc' }
            'X86' { 'i686-pc-windows-msvc' }
            'Arm64' { 'aarch64-pc-windows-msvc' }
        }
        $candidates = @(Join-Path $targetDir 'release\wappsw.exe')
        if ($target) { $candidates += Join-Path $targetDir "$target\release\wappsw.exe" }
        $newest = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
            ForEach-Object { Get-Item -LiteralPath $_ } |
            Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        if ($newest) { $Exe = $newest.FullName }
    }
}
if (-not $Exe) {
    throw "wappsw.exe not found. Run 'cargo build --release' or pass the executable path with -Exe."
}
if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) {
    throw "Executable not found: $Exe"
}
$source = (Resolve-Path -LiteralPath $Exe).ProviderPath
Write-Host "Using executable: $source"
$restartScript = Join-Path $PSScriptRoot '..\scripts\reboot-wappsw.ps1'
if (-not (Test-Path -LiteralPath $restartScript -PathType Leaf)) {
    throw "Missing $restartScript. Extract the full release ZIP or use a complete source checkout."
}

# Install under Program Files so the task always refers to a protected copy.
# OWNER RIGHTS removes the file owner's implicit right to change its ACL.
$installDir = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'wappsw'
$security = [Security.AccessControl.DirectorySecurity]::new()
$security.SetSecurityDescriptorSddlForm('O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICI;RC;;;OW)')
if (-not (Test-Path -LiteralPath $installDir)) {
    if ($PSVersionTable.PSEdition -eq 'Desktop') {
        [IO.Directory]::CreateDirectory($installDir, $security) | Out-Null
    } else {
        [IO.FileSystemAclExtensions]::Create([IO.DirectoryInfo]::new($installDir), $security)
    }
}
$directory = Get-Item -LiteralPath $installDir -Force
if (-not $directory.PSIsContainer -or ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw "The installation path must be a normal directory: $installDir"
}
$acl = Get-Acl -LiteralPath $installDir
$section = [Security.AccessControl.AccessControlSections]::Access
$actualDacl = $acl.GetSecurityDescriptorSddlForm($section) -replace '^D:PAI\(', 'D:P('
if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544' -or
    $actualDacl -ne $security.GetSecurityDescriptorSddlForm($section)) {
    throw "The installation directory does not have the expected owner and permissions: $installDir"
}
$exePath = Join-Path $installDir 'wappsw.exe'
$existing = Get-Item -LiteralPath $exePath -Force -ErrorAction SilentlyContinue
if ($existing -and ($existing.PSIsContainer -or ($existing.Attributes -band [IO.FileAttributes]::ReparsePoint))) {
    throw "The existing executable is not a normal file: $exePath"
}

$taskName = 'wappsw'
$action = New-ScheduledTaskAction -Execute $exePath
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $identity.Name
$principal = New-ScheduledTaskPrincipal -UserId $identity.Name -RunLevel Highest -LogonType Interactive
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -StartWhenAvailable -ExecutionTimeLimit ([TimeSpan]::Zero)

$stage = $null
$stagedHash = $null
$wasRunning = $false
try {
    if ($source -ne $exePath) {
        $stage = Join-Path $installDir ([guid]::NewGuid().ToString() + '.tmp')
        # Write a fresh file so ACLs from the download or checkout are never copied.
        $inputStream = [IO.File]::OpenRead($source)
        try {
            $outputStream = [IO.File]::Open($stage, [IO.FileMode]::CreateNew)
            try {
                $inputStream.CopyTo($outputStream)
            } finally {
                $outputStream.Dispose()
            }
        } finally {
            $inputStream.Dispose()
        }
        $stagedHash = (Get-FileHash -LiteralPath $stage -Algorithm SHA256).Hash
    }

    $wasRunning = & $restartScript -Action Stop
    if ($stage) {
        if ($existing) {
            [IO.File]::Replace($stage, $exePath, [NullString]::Value)
        } else {
            [IO.File]::Move($stage, $exePath)
        }
        if ((Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash -ne $stagedHash) {
            throw "The installed executable does not match the staged file: $exePath"
        }
        Write-Host "Installed $exePath (SHA-256: $stagedHash)."
    }

    Register-ScheduledTask -TaskName $taskName -TaskPath '\' -Action $action -Trigger $trigger `
        -Principal $principal -Settings $settings -Force | Out-Null
} catch {
    if ($wasRunning) {
        try {
            & $restartScript -Action Start
        } catch {
            Write-Warning "Could not restart the previous task: $_"
        }
    }
    throw
} finally {
    if ($stage -and (Test-Path -LiteralPath $stage)) {
        Remove-Item -LiteralPath $stage -Force
    }
}

Write-Host "Task '$taskName' registered: $exePath will launch elevated at logon."
& $restartScript -Action Start
Write-Host "To remove it later: Unregister-ScheduledTask -TaskName $taskName -Confirm:`$false"
