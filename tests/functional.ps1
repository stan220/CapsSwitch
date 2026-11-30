[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$PackageDirectory
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (-not ('CapsSwitch.NativeMethods' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace CapsSwitch
{
public static class NativeMethods
{
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindow(string className, string windowName);

    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);

    [DllImport("user32.dll")]
    public static extern IntPtr GetKeyboardLayout(uint threadId);

    [DllImport("user32.dll")]
    public static extern short GetKeyState(int virtualKey);

    [DllImport("user32.dll")]
    public static extern void keybd_event(byte virtualKey, byte scanCode, uint flags, UIntPtr extraInfo);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr window);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr window);

    [DllImport("user32.dll")]
    public static extern bool ShowWindowAsync(IntPtr window, int command);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowText(IntPtr window, StringBuilder text, int maximumLength);

    [StructLayout(LayoutKind.Sequential)]
    public struct NOTIFYICONIDENTIFIER
    {
        public int cbSize;
        public IntPtr hWnd;
        public uint uID;
        public Guid guidItem;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT
    {
        public int left;
        public int top;
        public int right;
        public int bottom;
    }

    [DllImport("user32.dll")]
    public static extern bool PostThreadMessage(uint threadId, uint message, UIntPtr wParam, IntPtr lParam);

    [DllImport("shell32.dll", PreserveSig = true)]
    public static extern int Shell_NotifyIconGetRect(ref NOTIFYICONIDENTIFIER identifier, out RECT iconLocation);
}
}
'@
}

function Wait-Until {
    param(
        [scriptblock]$Condition,
        [string]$Description,
        [int]$TimeoutSeconds = 10
    )

    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        if (& $Condition) {
            return
        }
        Start-Sleep -Milliseconds 100
    }

    throw "Timed out waiting for $Description."
}

function Assert-True {
    param(
        [bool]$Condition,
        [string]$Message
    )

    if (-not $Condition) {
        throw $Message
    }
}

function Test-ScheduledTask {
    & schtasks.exe /Query /TN CapsSwitch 2>$null | Out-Null
    return $LASTEXITCODE -eq 0
}

function Test-TrayIcon {
    $identifier = [CapsSwitch.NativeMethods+NOTIFYICONIDENTIFIER]::new()
    $identifier.cbSize = [Runtime.InteropServices.Marshal]::SizeOf($identifier)
    $identifier.guidItem = [Guid]::Parse('6dd2b279-d70c-4f35-a69f-3f535cd9887b')
    $rect = [CapsSwitch.NativeMethods+RECT]::new()
    $result = [CapsSwitch.NativeMethods]::Shell_NotifyIconGetRect([ref]$identifier, [ref]$rect)

    return $result -eq 0 -and $rect.right -gt $rect.left -and $rect.bottom -gt $rect.top
}

function Get-TrayLanguage {
    $window = [CapsSwitch.NativeMethods]::FindWindow('CapsSwitchTray', [NullString]::Value)
    if ($window -eq [IntPtr]::Zero) {
        return ''
    }

    $title = [Text.StringBuilder]::new(64)
    [void][CapsSwitch.NativeMethods]::GetWindowText($window, $title, $title.Capacity)
    return $title.ToString()
}

function Get-ShowStatus {
    $langBar = Get-ItemProperty -Path 'HKCU:\Software\Microsoft\CTF\LangBar' -ErrorAction SilentlyContinue
    if ($null -ne $langBar -and $langBar.PSObject.Properties.Name -contains 'ShowStatus') {
        return $langBar.ShowStatus
    }
    return $null
}

function Get-SystemIndicatorState {
    $options = Get-WinLanguageBarOption
    $showStatus = Get-ShowStatus
    return [PSCustomObject]@{
        Legacy = [bool]$options.IsLegacyLanguageBar
        Switching = [bool]$options.IsLegacySwitchingMode
        ShowStatus = $showStatus
    }
}

function Test-SystemIndicatorState {
    param([PSCustomObject]$Expected)

    $current = Get-SystemIndicatorState
    return $current.Legacy -eq $Expected.Legacy -and
        $current.Switching -eq $Expected.Switching -and
        $current.ShowStatus -eq $Expected.ShowStatus
}

function Wait-SystemIndicatorState {
    param(
        [PSCustomObject]$Expected,
        [string]$Description
    )

    Wait-Until { Test-SystemIndicatorState $Expected } $Description
}

function Restore-SystemIndicatorState {
    param([PSCustomObject]$State)

    $legacyArguments = @{}
    if ($State.Legacy) {
        $legacyArguments.UseLegacyLanguageBar = $true
    }
    Set-WinLanguageBarOption @legacyArguments -UseLegacySwitchMode:([bool]$State.Switching)

    if ($null -eq $State.ShowStatus) {
        if ($null -ne (Get-ShowStatus)) {
            Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\CTF\LangBar' -Name 'ShowStatus'
        }
    }
    else {
        New-Item -Path 'HKCU:\Software\Microsoft\CTF\LangBar' -Force | Out-Null
        Set-ItemProperty -Path 'HKCU:\Software\Microsoft\CTF\LangBar' -Name 'ShowStatus' -Value $State.ShowStatus
    }
}

$packagePath = (Resolve-Path $PackageDirectory).Path
$executablePath = Join-Path $packagePath 'caps-switch.exe'
$dllPath = Join-Path $packagePath 'caps_switch_hook.dll'
$configPath = Join-Path $packagePath 'config.toml'

foreach ($requiredFile in $executablePath, $dllPath, $configPath) {
    Assert-True (Test-Path $requiredFile -PathType Leaf) "Required package file is missing: $requiredFile"
}

$script:app = $null
$notepad = $null
$originalLanguages = $null
$originalConfig = $null
$originalIndicatorState = $null

function Start-CapsSwitch {
    $previous = $script:app
    $next = Start-Process -FilePath $executablePath -WorkingDirectory $packagePath -PassThru

    if ($null -ne $previous) {
        Wait-Until { $previous.HasExited } 'the previous CapsSwitch instance to exit'
    }

    $script:app = $next
    Wait-Until {
        if ($script:app.HasExited) {
            throw "CapsSwitch exited during startup with code $($script:app.ExitCode)."
        }
        [CapsSwitch.NativeMethods]::FindWindow('CapsSwitchMessageTarget', [NullString]::Value) -ne [IntPtr]::Zero
    } 'CapsSwitch to initialize its hooks'

    Wait-Until {
        @(Get-Process -Name caps-switch -ErrorAction SilentlyContinue).Count -eq 1
    } 'exactly one CapsSwitch process'

    Wait-Until { Test-TrayIcon } 'the CapsSwitch notification icon'
}

function Stop-CapsSwitchGracefully {
    $window = [CapsSwitch.NativeMethods]::FindWindow('CapsSwitchMessageTarget', [NullString]::Value)
    Assert-True ($window -ne [IntPtr]::Zero) 'The CapsSwitch message window was not found.'

    $processId = [uint32]0
    $threadId = [CapsSwitch.NativeMethods]::GetWindowThreadProcessId($window, [ref]$processId)
    $posted = [CapsSwitch.NativeMethods]::PostThreadMessage($threadId, 0x0012, [UIntPtr]::Zero, [IntPtr]::Zero)
    Assert-True $posted 'Failed to post WM_QUIT to CapsSwitch.'
    Wait-Until { $script:app.HasExited } 'CapsSwitch to exit gracefully'
}

function Get-NotepadLayout {
    $processId = [uint32]0
    $threadId = [CapsSwitch.NativeMethods]::GetWindowThreadProcessId($notepad.MainWindowHandle, [ref]$processId)
    return [CapsSwitch.NativeMethods]::GetKeyboardLayout($threadId)
}

try {
    $originalConfig = [IO.File]::ReadAllText($configPath)
    $originalLanguages = Get-WinUserLanguageList
    $originalIndicatorState = Get-SystemIndicatorState

    $testLanguages = New-WinUserLanguageList en-US
    $testLanguages.Add('ru-RU')
    Set-WinUserLanguageList -LanguageList $testLanguages -Force
    Start-Sleep -Seconds 1

    [IO.File]::WriteAllText($configPath, "method = `"winapi`"`noverlay = true`nautostart = true`n")

    $notepad = Start-Process notepad.exe -PassThru
    Wait-Until {
        $notepad.Refresh()
        -not $notepad.HasExited -and $notepad.MainWindowHandle -ne [IntPtr]::Zero
    } 'Notepad to open its window'

    [CapsSwitch.NativeMethods]::ShowWindowAsync($notepad.MainWindowHandle, 9) | Out-Null
    [CapsSwitch.NativeMethods]::SetForegroundWindow($notepad.MainWindowHandle) | Out-Null
    Wait-Until {
        [CapsSwitch.NativeMethods]::GetForegroundWindow() -eq $notepad.MainWindowHandle
    } 'Notepad to become the foreground window'

    Write-Host 'Checking startup and autostart creation'
    Start-CapsSwitch
    Wait-Until { Test-ScheduledTask } 'the CapsSwitch scheduled task to be created'
    Assert-True (Test-SystemIndicatorState $originalIndicatorState) 'Default startup changed the Windows input indicator settings.'

    $task = & schtasks.exe /Query /TN CapsSwitch /V /FO CSV | ConvertFrom-Csv
    Assert-True ($task.'Task To Run'.Contains($executablePath, [StringComparison]::OrdinalIgnoreCase)) 'The scheduled task does not point to the installed executable.'

    Write-Host 'Checking autostart removal and single-instance replacement'
    [IO.File]::WriteAllText($configPath, "method = `"winapi`"`noverlay = true`nautostart = false`n")
    Start-CapsSwitch
    Wait-Until { -not (Test-ScheduledTask) } 'the CapsSwitch scheduled task to be removed'

    $firstProcessId = $script:app.Id
    Start-CapsSwitch
    Assert-True ($script:app.Id -ne $firstProcessId) 'The replacement CapsSwitch process did not start.'
    Assert-True (@(Get-Process -Name caps-switch -ErrorAction SilentlyContinue).Count -eq 1) 'More than one CapsSwitch process is running.'

    Start-Sleep -Milliseconds 500
    [CapsSwitch.NativeMethods]::ShowWindowAsync($notepad.MainWindowHandle, 9) | Out-Null
    [CapsSwitch.NativeMethods]::SetForegroundWindow($notepad.MainWindowHandle) | Out-Null
    Wait-Until {
        [CapsSwitch.NativeMethods]::GetForegroundWindow() -eq $notepad.MainWindowHandle
    } 'Notepad to return to the foreground'

    Write-Host 'Checking graceful tray-menu shutdown and restart'
    Stop-CapsSwitchGracefully
    Start-CapsSwitch

    Start-Sleep -Milliseconds 500
    [CapsSwitch.NativeMethods]::ShowWindowAsync($notepad.MainWindowHandle, 9) | Out-Null
    [CapsSwitch.NativeMethods]::SetForegroundWindow($notepad.MainWindowHandle) | Out-Null
    Wait-Until {
        [CapsSwitch.NativeMethods]::GetForegroundWindow() -eq $notepad.MainWindowHandle
    } 'Notepad to return to the foreground after restart'

    Write-Host 'Checking Caps Lock layout switching and suppression'
    Assert-True (([CapsSwitch.NativeMethods]::GetKeyState(0x14) -band 1) -eq 0) 'Caps Lock was already enabled before the test.'
    $before = Get-NotepadLayout

    [CapsSwitch.NativeMethods]::keybd_event(0x14, 0, 0, [UIntPtr]::Zero)
    [CapsSwitch.NativeMethods]::keybd_event(0x14, 0, 2, [UIntPtr]::Zero)

    Wait-Until { (Get-NotepadLayout) -ne $before } 'Caps Lock to switch the input language'
    Assert-True (([CapsSwitch.NativeMethods]::GetKeyState(0x14) -band 1) -eq 0) 'Caps Lock changed the Caps Lock state.'

    Write-Host 'Checking the language overlay'
    $script:overlay = [IntPtr]::Zero
    $overlaySeen = $false
    for ($attempt = 0; $attempt -lt 40; $attempt++) {
        $script:overlay = [CapsSwitch.NativeMethods]::FindWindow('CapsSwitchOverlay', [NullString]::Value)
        if ($script:overlay -ne [IntPtr]::Zero -and [CapsSwitch.NativeMethods]::IsWindowVisible($script:overlay)) {
            $overlaySeen = $true
            break
        }
        Start-Sleep -Milliseconds 50
    }
    if (-not $overlaySeen) {
        throw 'The language overlay did not appear.'
    }

    $title = [Text.StringBuilder]::new(256)
    [void][CapsSwitch.NativeMethods]::GetWindowText($script:overlay, $title, $title.Capacity)
    Assert-True ($title.ToString() -in @('ENG', 'РУС')) "Unexpected language overlay text: $($title.ToString())"

    Wait-Until {
        -not [CapsSwitch.NativeMethods]::IsWindowVisible($script:overlay)
    } 'the language overlay to disappear'

    Write-Host 'Checking tray updates with the overlay disabled'
    [IO.File]::WriteAllText($configPath, "method = `"winapi`"`noverlay = false`nautostart = false`ntray = true`nhide_system_indicator = false`n")
    Start-CapsSwitch
    $before = Get-NotepadLayout
    $trayBefore = Get-TrayLanguage
    [CapsSwitch.NativeMethods]::keybd_event(0x14, 0, 0, [UIntPtr]::Zero)
    [CapsSwitch.NativeMethods]::keybd_event(0x14, 0, 2, [UIntPtr]::Zero)
    Wait-Until { (Get-NotepadLayout) -ne $before } 'Caps Lock to switch the input language with the overlay disabled'
    Wait-Until {
        $language = Get-TrayLanguage
        $language -ne $trayBefore -and $language -in @('ENG', 'РУС')
    } 'the tray language to update with the overlay disabled'

    Write-Host 'Checking automatic indicator hiding and orderly restoration'
    [IO.File]::WriteAllText($configPath, "method = `"winapi`"`noverlay = true`nautostart = false`ntray = true`nhide_system_indicator = true`n")
    Start-CapsSwitch
    $hiddenIndicatorState = [PSCustomObject]@{
        Legacy = $true
        Switching = $originalIndicatorState.Switching
        ShowStatus = 3
    }
    Wait-SystemIndicatorState $hiddenIndicatorState 'the hidden system indicator state'
    Start-CapsSwitch
    Wait-SystemIndicatorState $hiddenIndicatorState 'the hidden system indicator state after instance replacement'
    Stop-CapsSwitchGracefully
    Wait-SystemIndicatorState $originalIndicatorState 'system indicator restoration after orderly exit'

    Write-Host 'Checking restoration after forced termination'
    Start-CapsSwitch
    Wait-SystemIndicatorState $hiddenIndicatorState 'the hidden system indicator state before forced termination'
    Stop-Process -Id $script:app.Id -Force
    Wait-Until { $script:app.HasExited } 'CapsSwitch to terminate forcibly'

    [IO.File]::WriteAllText($configPath, "method = `"winapi`"`noverlay = true`nautostart = false`ntray = true`nhide_system_indicator = false`n")
    Start-CapsSwitch
    Wait-SystemIndicatorState $originalIndicatorState 'system indicator restoration after forced termination'
    Stop-CapsSwitchGracefully

    Write-Host 'All functional checks passed.'
}
finally {
    if ($null -ne $script:app) {
        Stop-Process -Id $script:app.Id -Force -ErrorAction SilentlyContinue
    }
    if ($null -ne $notepad) {
        Stop-Process -Id $notepad.Id -Force -ErrorAction SilentlyContinue
    }
    & schtasks.exe /Delete /TN CapsSwitch /F 2>$null | Out-Null

    if ($null -ne $originalConfig) {
        [IO.File]::WriteAllText($configPath, $originalConfig)
    }
    if ($null -ne $originalLanguages) {
        Set-WinUserLanguageList -LanguageList $originalLanguages -Force
    }
    if ($null -ne $originalIndicatorState) {
        Restore-SystemIndicatorState $originalIndicatorState
    }
    Remove-Item -Path 'HKCU:\Software\CapsSwitch\SystemIndicator' -Recurse -Force -ErrorAction SilentlyContinue
}

$global:LASTEXITCODE = 0
