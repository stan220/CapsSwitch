# Tray Language Indicator Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a dynamic CapsSwitch language icon to the Windows notification area and optionally hide/restorably manage the standard Input Indicator.

**Architecture:** Keep the existing Win32 message loop and hooks. Add focused modules for configuration, tray UI, and transactional per-user language-bar settings; reuse the existing layout discovery, naming, and switching functions rather than creating a second input engine.

**Tech Stack:** Rust 2021, `windows` 0.58 Win32 APIs, Windows PowerShell International cmdlets, PowerShell functional tests.

**Spec:** `docs/superpowers/specs/2026-11-26-tray-language-indicator-design.md`

## Global Constraints

- Do not add a TOML, JSON, tray, or GUI dependency; use the existing parser, GDI, Win32, and built-in Windows PowerShell.
- `tray` defaults to `true`; `hide_system_indicator` defaults to `false`.
- Never disable CTFMON, TSF, IME, or thread input management; never write `UserPreferencesMask` directly.
- Modify only the current user's settings and attempt hiding only after successful tray creation.
- Preserve `IsLegacySwitchingMode`; do not overwrite settings changed externally after CapsSwitch applied its state.
- Keep CapsLock switching and overlay behavior working when either new subsystem fails.

## Review Focus

- Missing `ShowStatus`: restoration must delete the value rather than invent a default; pinned by `recovery_restores_absent_show_status` in Task 4.
- Forced termination during a partial change: recovery reverts only CapsSwitch target values; pinned by `incomplete_recovery_preserves_external_values` in Task 4.
- Malformed PowerShell output: no registry or language-bar mutation may follow; pinned by `parse_language_bar_output_rejects_invalid_fields` in Task 5.
- Duplicate language labels: menu commands must resolve the original `HKL` by position, not label; pinned by `layout_menu_ids_resolve_duplicate_labels_by_position` in Task 3.
- Tray initialization failure: hiding must remain untouched; pinned by `hide_requires_requested_and_ready_tray` in Task 5.

---

### Task 1: Configuration Module

**Files:**
- Create: `src/config.rs`
- Modify: `src/main.rs:53-59,88-120,663-665`
- Modify: `config.toml`

**Interfaces:**
- Consumes: existing executable-adjacent `config.toml` format.
- Produces: `Config { method: SwitchMethod, overlay: bool, autostart: bool, tray: bool, hide_system_indicator: bool }`, `Config::load() -> Self`, and `SwitchMethod::{WinApi, AltShift}` for the main module.

- [ ] **Step 1: Write failing configuration tests**

Declare `mod config` in `src/main.rs`. In `src/config.rs` tests, call `Config::from_str` and assert defaults `winapi/true/true/true/false`, explicit `tray = false`, explicit `hide_system_indicator = true`, and that comments or unrelated/malformed lines do not change defaults.

- [ ] **Step 2: Run tests and verify the new module is absent**

Run: `cargo test`
Expected: FAIL because `src/config.rs` does not yet provide `Config::from_str`.

- [ ] **Step 3: Implement configuration parsing and move existing readers**

Implement `Config::load() -> Self`, private `Config::from_str(&str) -> Self`, and the moved `SwitchMethod`. Preserve the existing permissive parsing and defaults; do not add a parser dependency.

- [ ] **Step 4: Replace the main module's separate configuration statics**

Use one `OnceLock<Config>` and `Config::load()`. Keep `configure_autostart` behavior unchanged and add the two shipped keys to `config.toml`.

- [ ] **Step 5: Run tests and commit**

Run: `cargo test`
Expected: all configuration tests and existing tests PASS.

```bash
git add src/config.rs src/main.rs config.toml
git commit -m "Add tray indicator configuration"
```

### Task 2: Tray Icon Lifecycle and Dynamic Rendering

**Files:**
- Create: `src/tray.rs`
- Modify: `Cargo.toml:15-25`
- Modify: `src/main.rs:150-179,214-231,253-282,569-632,663-715`
- Modify: `tests/functional.ps1`

**Interfaces:**
- Consumes: `Config::tray`, existing `current_keyboard_layout() -> Option<HKL>`, and `language_name(HKL) -> String`.
- Produces: `tray::create() -> windows::core::Result<()>`, `tray::refresh(language: &str)`, `tray::destroy()`, and public test GUID `6dd2b279-d70c-4f35-a69f-3f535cd9887b`.

- [ ] **Step 1: Add a failing functional icon assertion**

Add a `Shell_NotifyIconGetRect` P/Invoke helper using `NOTIFYICONIDENTIFIER` and the GUID above. After `Start-CapsSwitch`, require a successful result and a non-empty rectangle. Leave `hide_system_indicator` at its default in this task.

- [ ] **Step 2: Run the functional test and verify the icon is missing**

Run on Windows with a built package: `tests/functional.ps1 -PackageDirectory <package>`
Expected: FAIL at the notification-icon rectangle assertion while existing startup checks still pass.

- [ ] **Step 3: Implement the tray window and icon registration**

Enable the required `windows` shell and menu features. In `src/tray.rs`, own a hidden top-level `CapsSwitchTray` window, stable GUID, `TaskbarCreated` registration, callback message, and current `HICON`. Register `NOTIFYICON_VERSION_4`; implement `create`, `refresh`, `destroy`, and re-add on `TaskbarCreated` as described in the spec.

- [ ] **Step 4: Render and update the language icon**

Render the supplied short language with Segoe UI, the Windows accent color, contrasting text, and small-icon metrics. Use `NIM_MODIFY` for updates and destroy replaced `HICON`/GDI objects. Make refresh failures nonfatal.

- [ ] **Step 5: Integrate startup, refresh, and shutdown**

Declare `mod tray`. Create the tray only when configured, perform the initial refresh, refresh after actual layout queries on shell/activation/delayed events independently of overlay grace and `LAST_LAYOUT`, and destroy it during orderly shutdown. Expose existing layout helpers as `pub(crate)` only as needed.

- [ ] **Step 6: Run tests and commit**

Run: `cargo test` and `tests/functional.ps1 -PackageDirectory <package>` on Windows.
Expected: PASS, including icon discovery and all pre-existing checks.

```bash
git add Cargo.toml Cargo.lock src/main.rs src/tray.rs tests/functional.ps1
git commit -m "Add dynamic tray language icon"
```

### Task 3: Tray Layout Menu and Orderly Exit

**Files:**
- Modify: `src/tray.rs`
- Modify: `src/main.rs:150-179,265-282`
- Modify: `tests/functional.ps1`

**Interfaces:**
- Consumes: `tray::{create, refresh, destroy}` from Task 2.
- Produces: `keyboard_layouts() -> Vec<HKL>` and `activate_keyboard_layout(window: HWND, layout: HKL) -> bool` from the main module; tray Exit posts `WM_QUIT` to the application thread.

- [ ] **Step 1: Write a failing menu-position unit test**

Test `layout_menu_ids_resolve_duplicate_labels_by_position` through private `layout_command_id(index: usize) -> u32` and `command_layout(layouts: &[HKL], command_id: u32) -> Option<HKL>`: construct two different `HKL` values that would share a language label and assert their generated command IDs map back to the respective original `HKL`, not to a label lookup.

- [ ] **Step 2: Run tests and verify menu mapping is absent**

Run: `cargo test`
Expected: FAIL on the missing menu mapping implementation.

- [ ] **Step 3: Extract layout listing and activation helpers**

Implement `keyboard_layouts() -> Vec<HKL>` and `activate_keyboard_layout(HWND, HKL) -> bool`; make `next_keyboard_layout` and the existing WinAPI switch path use them without changing behavior.

- [ ] **Step 4: Implement layout and application menus**

On `NIN_SELECT`/`NIN_KEYSELECT`, build a position-indexed layout menu with the active entry checked and activate the selected `HKL` in the foreground window. On `WM_CONTEXTMENU`, show **Exit** and call `PostQuitMessage(0)`. Use the required `TrackPopupMenu` foreground/`WM_NULL` sequence.

- [ ] **Step 5: Add a functional orderly-shutdown helper and verify regression behavior**

Add `PostThreadMessageW(WM_QUIT)` using the thread from `CapsSwitchMessageTarget`, wait for process exit, and restart for the remaining checks. Verify the existing CapsLock and overlay scenario still passes with the tray present.

- [ ] **Step 6: Run tests and commit**

Run: `cargo test` and the functional script on Windows.
Expected: PASS; graceful exit and restart leave exactly one running instance.

```bash
git add src/main.rs src/tray.rs tests/functional.ps1
git commit -m "Add tray layout menu and exit"
```

### Task 4: System Indicator Transaction and Backup State

**Files:**
- Create: `src/system_indicator.rs`
- Modify: `src/main.rs`
- Modify: `Cargo.toml:15-25`

**Interfaces:**
- Consumes: the state values specified in the design document.
- Produces: private `IndicatorState { legacy_language_bar: bool, legacy_switching_mode: bool, show_status: Option<u32> }`, backup load/save/clear helpers, and `recovery_state(original: &IndicatorState, applied: &IndicatorState, current: &IndicatorState, complete: bool) -> IndicatorState` used by Task 5.

- [ ] **Step 1: Write failing recovery tests**

Declare `mod system_indicator` in `src/main.rs`. Add tests for complete restoration, external-change preservation, incomplete restoration, `recovery_restores_absent_show_status`, and `incomplete_recovery_preserves_external_values`. Use `legacy_language_bar = true` and `show_status = Some(3)` as CapsSwitch targets.

- [ ] **Step 2: Run tests and verify recovery logic is absent**

Run: `cargo test`
Expected: FAIL on the missing state/recovery implementation.

- [ ] **Step 3: Implement pure recovery logic and registry backup helpers**

Implement recovery so complete transactions restore only an exact applied-state match, while incomplete transactions revert each field only when its current value equals the CapsSwitch target. Implement HKCU backup persistence, including `Option<u32>` and transaction completeness, using `Win32_System_Registry`; no shared registry values may be overwritten.

- [ ] **Step 4: Run tests and commit**

Run: `cargo test`
Expected: all recovery and configuration tests PASS.

```bash
git add Cargo.toml Cargo.lock src/main.rs src/system_indicator.rs
git commit -m "Add system indicator settings recovery"
```

### Task 5: Automatic Hiding and Functional Restoration Tests

**Files:**
- Modify: `src/system_indicator.rs`
- Modify: `src/main.rs`
- Modify: `tests/functional.ps1`

**Interfaces:**
- Consumes: `Config::hide_system_indicator`, Task 2 tray readiness, and Task 4 state/backup helpers.
- Produces: `system_indicator::configure(requested: bool, tray_ready: bool)` for startup and `system_indicator::restore()` for orderly shutdown.

- [ ] **Step 1: Write failing parser and gating tests**

Test valid `1;0` and `0;1` PowerShell output, `parse_language_bar_output_rejects_invalid_fields`, and `hide_requires_requested_and_ready_tray` for all four boolean combinations of private `should_hide(requested: bool, tray_ready: bool) -> bool`. The parser returns `(IsLegacyLanguageBar, IsLegacySwitchingMode)` and accepts whitespace only around fields.

- [ ] **Step 2: Run tests and verify the adapter is absent**

Run: `cargo test`
Expected: FAIL on missing parser/gating functions.

- [ ] **Step 3: Implement the PowerShell adapter and transactional configure/restore**

Use `powershell.exe -NoProfile -NonInteractive` with `CREATE_NO_WINDOW`. Read `Get-WinLanguageBarOption` as `0/1;0/1`; call `Set-WinLanguageBarOption` with explicit legacy and switching switches; recover an existing incomplete transaction before applying a new request, persist originals before mutation, verify results, roll back failures, and reuse existing backups without capturing the hidden state as original. `restore()` applies Task 4 rules and clears completed recovery records.

- [ ] **Step 4: Integrate startup and shutdown**

Call `configure(hide_system_indicator, tray_ready)` after tray initialization and `restore()` during orderly shutdown. Do not terminate the application or show a recurring dialog on errors.

- [ ] **Step 5: Extend functional tests for hiding, crash recovery, and restoration**

Snapshot and independently restore Windows language-bar state in `finally`. Verify default startup causes no change; with both new options enabled, wait for legacy mode and `ShowStatus = 3` while preserving switching mode. Test orderly restoration, then simulate forced termination followed by startup with hiding disabled and verify recovery.

- [ ] **Step 6: Run tests and commit**

Run: `cargo test` and `tests/functional.ps1 -PackageDirectory <package>` on Windows.
Expected: PASS, with the original Windows state restored by the test itself in `finally`.

```bash
git add src/main.rs src/system_indicator.rs tests/functional.ps1
git commit -m "Add automatic standard indicator hiding"
```

### Task 6: Documentation and Full Verification

**Files:**
- Modify: `README.md`
- Modify: `config.toml`
- Modify: `tests/functional.ps1` only if final verification exposes a test defect

**Interfaces:**
- Consumes: the complete behavior from Tasks 1-5.
- Produces: user-facing setup, restoration, and limitation instructions matching the implementation.

- [ ] **Step 1: Document configuration and recovery**

Describe dynamic tray behavior, layout/application menus, overflow promotion, the two new options, possible sign-out requirement, orderly restoration, and the unsupported/undocumented nature of `ShowStatus = 3`. Do not claim guaranteed visibility or Win+Space replacement.

- [ ] **Step 2: Run formatting, unit tests, and release builds**

Run on Windows:

```powershell
cargo fmt --check
cargo test
cargo build --locked --release --target x86_64-pc-windows-msvc
cargo build --locked --release --target i686-pc-windows-msvc
cargo build --locked --release --target aarch64-pc-windows-msvc
```

Expected: all commands exit successfully.

- [ ] **Step 3: Run the packaged end-to-end scenario**

Run the functional script against the actual x86-64 release package and the existing negative control without the hook DLL. If the environment is interactive, exercise the tray menu by mouse and keyboard, common DPI scales, CapsLock/Alt+Shift/Win+Space updates, Explorer restart, sign-out/sign-in hiding, external-setting preservation, and orderly restoration; otherwise record the uncovered manual items as unverified rather than claiming coverage.

- [ ] **Step 4: Review the final diff and repository state**

Check that README/config agree with defaults, no generated logs/packages are tracked, and no unrelated behavior changed. Run `git status --short` and `git diff --check`.

- [ ] **Step 5: Commit documentation and verification fixes**

```bash
git add README.md config.toml tests/functional.ps1
git commit -m "Document tray language indicator"
```
