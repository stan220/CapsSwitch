# Tray Language Indicator Design

## Context

CapsSwitch currently switches the active Windows input layout with Caps Lock and displays a temporary centered overlay. It already discovers the foreground thread's `HKL`, lists installed layouts, formats short language names, and receives shell notifications when the input language or active window changes. It has no persistent notification-area icon.

The feature adds a CapsSwitch-owned tray indicator that can replace the Windows Input Indicator. It also adds an opt-in mechanism that hides the Windows indicator without disabling input services. The Windows setting that hides the legacy language bar is not fully documented, so the application must preserve the user's previous state and provide a restoration path.

## Goals

- Display the active input language as a persistent CapsSwitch notification-area icon.
- Update the icon after Caps Lock, Alt+Shift, Win+Space, language-bar changes, and foreground-window changes.
- Let the user select an installed layout from the icon.
- Recreate the icon after Explorer restarts.
- Optionally hide the standard Windows Input Indicator for the current user.
- Preserve and restore the user's language-bar settings without changing the per-window input-mode preference.
- Keep CapsLock switching and the existing overlay working if tray setup or system configuration fails.

## Non-goals

- Replacing the Win+Space flyout or the sign-in-screen indicator.
- Injecting into Explorer, `ctfmon.exe`, or another process.
- Disabling `ctfmon.exe`, Text Services Framework, thread input management, or IME components.
- Automatically restarting Explorer, signing the user out, or rebooting Windows.
- Forcing the CapsSwitch icon to remain visible outside the Windows 11 overflow area; icon promotion remains under user control.
- Adding a general settings UI or live configuration reload.

## Configuration

Extend the existing executable-adjacent `config.toml` with:

```toml
tray = true
hide_system_indicator = false
```

`tray` defaults to `true` when omitted. `hide_system_indicator` defaults to `false`, so upgrading does not change Windows settings without explicit consent. Configuration remains read at startup; changing it requires an application restart.

The shipped `config.toml`, README, and functional-test configurations will document and exercise both options.

## Components

### `src/config.rs`

Move the existing configuration lookup and readers into a focused module. Add a small `Config` value containing the switch method, overlay, autostart, tray, and system-indicator preferences. Keep the existing permissive line parser and defaults rather than adding a TOML dependency.

Unit tests will cover present, missing, malformed, and commented values, including defaults for the new options.

### `src/tray.rs`

Own a hidden top-level `WS_EX_TOOLWINDOW` window, a stable notification-icon GUID, the current `HICON`, and the icon callback message. A top-level window is required because `TaskbarCreated` is broadcast to top-level windows; the existing `HWND_MESSAGE` target cannot receive that broadcast.

Use `Shell_NotifyIconW` with `NOTIFYICON_VERSION_4` and `NIF_GUID`:

- `NIM_ADD` at startup and after `TaskbarCreated`;
- `NIM_MODIFY` when the language changes;
- `NIM_DELETE` during orderly shutdown.

Render the same short language text used by the overlay into a new `HICON` through the existing GDI style: Segoe UI, the Windows accent color, and a contrasting foreground. Release replaced icon handles and all GDI resources. Use the small-icon system metrics so the source bitmap follows the current system scale.

Handle `NIN_SELECT` and `NIN_KEYSELECT` as the layout-list action. Handle `WM_CONTEXTMENU` as the application-menu action. Follow the usual `TrackPopupMenu` foreground-window and `WM_NULL` message sequence so menu dismissal and focus behave correctly.

The layout menu contains entries from `GetKeyboardLayoutList`, labels them with the existing language formatter, and checks the active entry. Selecting an entry posts `WM_INPUTLANGCHANGEREQUEST` to the foreground window with the selected `HKL`, reusing the same activation path as CapsLock switching. The application menu contains **Exit**, which initiates the existing orderly shutdown path.

Expose a small interface to the main module for creation, language refresh, and destruction. Do not duplicate layout discovery or switching logic inside the tray module.

### `src/system_indicator.rs`

Manage the per-user Windows state and a CapsSwitch-owned backup under `HKCU\Software\CapsSwitch\SystemIndicator` through the Win32 registry API.

The backed-up state contains:

- whether the legacy language bar was enabled;
- whether legacy per-window switching was enabled;
- the previous `HKCU\Software\Microsoft\CTF\LangBar\ShowStatus` value and whether it existed;
- the values CapsSwitch applied;
- a transaction state that distinguishes an incomplete change from an applied one.

Use the built-in Windows PowerShell `Get-WinLanguageBarOption` and `Set-WinLanguageBarOption` cmdlets with `-NoProfile -NonInteractive`. Read the two boolean properties in a stable machine-readable text format. When applying the hidden state:

1. Read and persist the original state before modifying Windows. If a CapsSwitch backup already exists from a previous run, reuse its original state instead of capturing the currently hidden state as the original.
2. Call `Set-WinLanguageBarOption -UseLegacyLanguageBar`, explicitly passing the current `IsLegacySwitchingMode` value so it is not reset.
3. Set `ShowStatus` to `3` (`Hidden`). Restore an absent original value during rollback by deleting `ShowStatus`, not by inventing a default.
4. Verify the resulting state and mark the transaction applied only after both changes succeed.

PowerShell failures, malformed output, and registry failures are nonfatal to the rest of CapsSwitch. An incomplete transaction is rolled back before normal startup continues. Hiding is attempted only when the tray icon was created successfully.

On orderly Exit, and at startup when `hide_system_indicator = false`, restore an applied backup only if all current values still equal the values CapsSwitch applied. If any value differs, treat it as a user change and leave the current Windows state untouched. Clear the CapsSwitch backup after either outcome.

For an incomplete transaction found after a forced termination, revert each setting independently only when its current value equals the corresponding CapsSwitch target value. Leave values that already match the original or have an unrelated external value untouched, then clear the incomplete backup. This makes crash recovery possible without treating every partial change as CapsSwitch-owned.

The README will explain that the visual change can require signing out and back in because `ctfmon.exe` owns the language-bar UI. CapsSwitch will not force that sign-out.

## Main-loop Integration

Initialize the tray after the existing message target and hooks are available, then apply system-indicator hiding only after successful tray creation. Keep initialization failures isolated from the keyboard and shell hooks.

After querying the actual foreground-thread layout, pass the formatted language to the tray. Refresh it on initial startup, language-change notifications, activation changes, and the existing delayed layout check. The tray refresh must not be suppressed by the overlay's activation grace period or by the overlay's `LAST_LAYOUT` change detection.

The existing thread message loop dispatches messages for both the current windows and the tray window. On `WM_QUIT`, destroy the tray icon, restore managed system settings when appropriate, unhook existing hooks, and release existing resources in a defined order.

## Error Handling and Safety

- Tray creation failure leaves the standard Windows indicator untouched; CapsLock switching and overlays continue.
- Icon-update failure releases temporary resources and is retried on the next layout notification or `TaskbarCreated`.
- System-configuration failure does not terminate the application and does not produce a dialog on every autostart.
- CapsSwitch never writes the shared `UserPreferencesMask` binary value directly.
- CapsSwitch never disables CTFMON, TSF, IME, or thread input management.
- The existing single-instance behavior prevents concurrent settings transactions.
- Settings changed externally while CapsSwitch is running are not overwritten during restoration.
- No system-wide registry keys or other users' profiles are modified.

## Verification

### Automated

Run Windows `cargo test` for configuration and system-state transition tests. Keep the existing release builds for x86-64, i686, and ARM64.

Extend `tests/functional.ps1` to:

- snapshot and independently restore `Get-WinLanguageBarOption` and `ShowStatus` in `finally`;
- verify the default configuration does not change the standard indicator state;
- start CapsSwitch with the tray and hiding enabled;
- locate the icon using `Shell_NotifyIconGetRect` and its stable GUID;
- verify legacy mode and `ShowStatus = 3` while preserving the original switching mode;
- exercise CapsLock switching and the existing overlay with the tray active;
- trigger orderly shutdown and verify removal/restoration behavior;
- verify startup with hiding disabled restores a previously applied CapsSwitch transaction.

### Manual

On Windows 10 and Windows 11:

- pin the CapsSwitch icon from overflow if necessary and check its text at common DPI scales;
- select layouts with mouse and keyboard through the tray menu;
- switch with CapsLock, Alt+Shift, and Win+Space and confirm icon updates;
- restart Explorer and confirm icon recovery;
- enable hiding, sign out and in if needed, and confirm that only the CapsSwitch indicator remains;
- change language-bar settings externally and confirm CapsSwitch does not overwrite them on exit;
- exit CapsSwitch and confirm restoration when no external changes occurred.

## Assumptions

- The requested work includes both the replacement tray indicator and automatic hiding.
- The initial menu uses the existing short language names; it does not attempt to add full IME or keyboard-layout management.
- A hidden CapsSwitch icon in the Windows overflow area is acceptable until the user promotes it.
- The undocumented `ShowStatus` behavior requires validation on supported Windows builds and may need a manual-settings fallback in the README.

## References

- Microsoft Learn: `Shell_NotifyIconW` and notification-area guidance.
- Microsoft Learn: `TaskbarCreated` taskbar recreation notification.
- Microsoft Learn: `GetKeyboardLayout`, `GetKeyboardLayoutList`, and `WM_INPUTLANGCHANGEREQUEST`.
- Microsoft Learn: `Get-WinLanguageBarOption` and `Set-WinLanguageBarOption`.
- Microsoft Support: Input Indicator and legacy language-bar settings.
