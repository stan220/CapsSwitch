# CapsSwitch

<img src="assets/icon/CapsSwitch.svg" alt="CapsSwitch" width="128">

CapsLock switches the Windows input language. A small popup shows the new language for half a second. Caps Lock itself stays off. A persistent tray icon shows the active language and provides a layout menu.

The popup also appears when the layout is changed with Alt+Shift, Win+Space, or the language bar. Switching between windows does not trigger it.

## Download

[Releases](https://github.com/stan220/CapsSwitch/releases) contain ZIP packages for Windows 10/11 on x86-64, 32-bit x86, and ARM64. Each package includes the executable, the matching DLL, and the default configuration.

## Build

Requires Rust and Windows 10/11 x86-64.

```powershell
cargo build --release
```

Copy these files from `target/release` into one folder:

```text
caps-switch.exe
caps_switch_hook.dll
config.toml
```

Run `caps-switch.exe`. There is no console window. On administrator accounts, approve the UAC prompt so the app can also work in elevated windows such as Task Manager. To close it, right-click the CapsSwitch tray icon and select **Exit**.

## Settings

`config.toml` next to the executable:

```toml
method = "winapi"
overlay = true
autostart = true
tray = true
hide_system_indicator = false
```

`winapi` switches the layout directly. `alt_shift` sends Left Alt+Shift instead.

Set `overlay = false` if you only need CapsLock switching without the popup.

Autostart is enabled with `autostart = true`. The app creates a Task Scheduler entry that starts it at logon with the highest available privileges. Set `autostart = false` to remove the entry.

With `tray = true`, the icon follows the active layout. Left-click it to select an installed layout, or right-click it to exit CapsSwitch. Windows controls notification-area placement: on Windows 11, promote the icon from the overflow area if you want it always visible. Set `tray = false` to disable the icon.

`hide_system_indicator = true` hides the standard Windows Input Indicator after the CapsSwitch icon is created successfully. The setting is opt-in and applies only to the current user. CapsSwitch preserves the per-window input-mode preference, saves the previous language-bar state in `HKCU\Software\CapsSwitch\SystemIndicator`, and restores it on orderly exit or on the next startup with this option set to `false`. Settings changed externally are not overwritten.

This hiding method enables the legacy language bar and sets its undocumented `ShowStatus` value to `3` (`Hidden`). It does not disable CTFMON, Text Services Framework, or IME, but compatibility with future Windows builds is not guaranteed. Signing out and back in may be required before the visual change takes effect. The Win+Space switcher and the sign-in-screen indicator are not replaced.

Restart the app after editing the file. Without the file, the defaults are `winapi`, `overlay = true`, `autostart = true`, `tray = true`, and `hide_system_indicator = false`.

## Notes

The DLL is required for layout-change notifications. It uses `WH_SHELL`; the popup itself is a layered Win32 window with a rounded region and alpha fading. The tray icon uses `Shell_NotifyIconW` and is recreated when Explorer broadcasts `TaskbarCreated`.

## License

MIT
