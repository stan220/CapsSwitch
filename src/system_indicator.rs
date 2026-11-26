use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_BINARY, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const BACKUP_PATH: PCWSTR = w!("Software\\CapsSwitch\\SystemIndicator");
const BACKUP_VALUE: PCWSTR = w!("State");
const BACKUP_VERSION: u32 = 1;
const BACKUP_SIZE: usize = 40;
const LANG_BAR_PATH: PCWSTR = w!("Software\\Microsoft\\CTF\\LangBar");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct IndicatorState {
    legacy_language_bar: bool,
    legacy_switching_mode: bool,
    show_status: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Backup {
    original: IndicatorState,
    applied: IndicatorState,
    complete: bool,
}

fn recovery_state(
    original: &IndicatorState,
    applied: &IndicatorState,
    current: &IndicatorState,
    complete: bool,
) -> IndicatorState {
    if complete {
        return if current == applied {
            *original
        } else {
            *current
        };
    }

    IndicatorState {
        legacy_language_bar: if current.legacy_language_bar == applied.legacy_language_bar {
            original.legacy_language_bar
        } else {
            current.legacy_language_bar
        },
        legacy_switching_mode: if current.legacy_switching_mode == applied.legacy_switching_mode {
            original.legacy_switching_mode
        } else {
            current.legacy_switching_mode
        },
        show_status: if current.show_status == applied.show_status {
            original.show_status
        } else {
            current.show_status
        },
    }
}

fn restoration_backup(backup: &Backup, current: &IndicatorState) -> Backup {
    let mut checkpoint = *backup;
    if checkpoint.complete && current == &checkpoint.applied {
        checkpoint.complete = false;
    }
    checkpoint
}

fn registry_error(status: WIN32_ERROR) -> Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(Error::from_win32())
    }
}

fn read_dword(key: HKEY, name: PCWSTR) -> Result<Option<u32>> {
    unsafe {
        let mut kind = REG_VALUE_TYPE::default();
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        let status = RegQueryValueExW(
            key,
            name,
            None,
            Some(&mut kind),
            Some((&mut value as *mut u32).cast::<u8>()),
            Some(&mut size),
        );
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        registry_error(status)?;
        if kind != REG_DWORD || size != size_of::<u32>() as u32 {
            return Err(Error::from_win32());
        }
        Ok(Some(value))
    }
}

fn encode_backup(backup: &Backup) -> [u8; BACKUP_SIZE] {
    let fields = [
        BACKUP_VERSION,
        backup.original.legacy_language_bar.into(),
        backup.original.legacy_switching_mode.into(),
        backup.original.show_status.is_some().into(),
        backup.original.show_status.unwrap_or(0),
        backup.applied.legacy_language_bar.into(),
        backup.applied.legacy_switching_mode.into(),
        backup.applied.show_status.is_some().into(),
        backup.applied.show_status.unwrap_or(0),
        backup.complete.into(),
    ];
    let mut bytes = [0u8; BACKUP_SIZE];
    for (chunk, value) in bytes.chunks_exact_mut(4).zip(fields) {
        chunk.copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn decode_backup(bytes: &[u8]) -> Option<Backup> {
    if bytes.len() != BACKUP_SIZE {
        return None;
    }
    let mut fields = [0u32; BACKUP_SIZE / 4];
    for (field, chunk) in fields.iter_mut().zip(bytes.chunks_exact(4)) {
        *field = u32::from_le_bytes(chunk.try_into().ok()?);
    }
    if fields[0] != BACKUP_VERSION {
        return None;
    }

    fn boolean(value: u32) -> Option<bool> {
        match value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn state(fields: &[u32]) -> Option<IndicatorState> {
        let show_status = match fields[2] {
            0 if fields[3] == 0 => None,
            1 => Some(fields[3]),
            _ => return None,
        };
        Some(IndicatorState {
            legacy_language_bar: boolean(fields[0])?,
            legacy_switching_mode: boolean(fields[1])?,
            show_status,
        })
    }

    Some(Backup {
        original: state(&fields[1..5])?,
        applied: state(&fields[5..9])?,
        complete: boolean(fields[9])?,
    })
}

fn load_backup() -> Result<Option<Backup>> {
    let key = unsafe {
        let mut key = HKEY::default();
        let status = RegOpenKeyExW(HKEY_CURRENT_USER, BACKUP_PATH, 0, KEY_READ, &mut key);
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        registry_error(status)?;
        key
    };

    let backup = unsafe {
        let mut kind = REG_VALUE_TYPE::default();
        let mut bytes = [0u8; BACKUP_SIZE];
        let mut size = BACKUP_SIZE as u32;
        let status = RegQueryValueExW(
            key,
            BACKUP_VALUE,
            None,
            Some(&mut kind),
            Some(bytes.as_mut_ptr()),
            Some(&mut size),
        );
        let _ = RegCloseKey(key);
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status == ERROR_MORE_DATA {
            clear_backup()?;
            return Ok(None);
        }
        registry_error(status)?;
        (kind == REG_BINARY && size == BACKUP_SIZE as u32)
            .then(|| decode_backup(&bytes))
            .flatten()
    };
    if backup.is_none() {
        clear_backup()?;
    }
    Ok(backup)
}

fn set_dword(key: HKEY, name: PCWSTR, value: u32) -> Result<()> {
    unsafe {
        let bytes =
            std::slice::from_raw_parts((&value as *const u32).cast::<u8>(), size_of::<u32>());
        registry_error(RegSetValueExW(key, name, 0, REG_DWORD, Some(bytes)))
    }
}

fn save_backup(backup: &Backup) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            BACKUP_PATH,
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        registry_error(status)?;

        let bytes = encode_backup(backup);
        let result = registry_error(RegSetValueExW(
            key,
            BACKUP_VALUE,
            0,
            REG_BINARY,
            Some(&bytes),
        ));
        let _ = RegCloseKey(key);
        result
    }
}

fn clear_backup() -> Result<()> {
    unsafe {
        let status = RegDeleteKeyW(HKEY_CURRENT_USER, BACKUP_PATH);
        if status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            registry_error(status)
        }
    }
}

fn parse_language_bar_output(output: &str) -> Result<(bool, bool)> {
    let mut fields = output.trim().split(';');
    let parse = |value: Option<&str>| match value.map(str::trim) {
        Some("0") => Some(false),
        Some("1") => Some(true),
        _ => None,
    };
    let legacy = parse(fields.next()).ok_or_else(Error::from_win32)?;
    let switching = parse(fields.next()).ok_or_else(Error::from_win32)?;
    if fields.next().is_some() {
        return Err(Error::from_win32());
    }
    Ok((legacy, switching))
}

fn should_hide(requested: bool, tray_ready: bool) -> bool {
    requested && tray_ready
}

fn run_powershell(command: &str) -> Result<String> {
    let command = format!("$ErrorActionPreference = 'Stop'; {command}");
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()?;
    if !output.status.success() {
        return Err(Error::from_win32());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn read_language_bar_options() -> Result<(bool, bool)> {
    let output = run_powershell(
        "$o = Get-WinLanguageBarOption -ErrorAction Stop; if ($null -eq $o -or $null -eq $o.IsLegacyLanguageBar -or $null -eq $o.IsLegacySwitchingMode) { throw 'Invalid language bar state' }; '{0};{1}' -f [int]$o.IsLegacyLanguageBar, [int]$o.IsLegacySwitchingMode",
    )?;
    parse_language_bar_output(&output)
}

fn set_language_bar_options(legacy: bool, switching: bool) -> Result<()> {
    let legacy_argument = if legacy { "-UseLegacyLanguageBar " } else { "" };
    let switching_argument = if switching { "$true" } else { "$false" };
    run_powershell(&format!(
        "Set-WinLanguageBarOption -ErrorAction Stop {legacy_argument}-UseLegacySwitchMode:{switching_argument}"
    ))?;
    Ok(())
}

fn read_show_status() -> Result<Option<u32>> {
    let key = unsafe {
        let mut key = HKEY::default();
        let status = RegOpenKeyExW(HKEY_CURRENT_USER, LANG_BAR_PATH, 0, KEY_READ, &mut key);
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        registry_error(status)?;
        key
    };
    let value = read_dword(key, w!("ShowStatus"));
    unsafe {
        let _ = RegCloseKey(key);
    }
    value
}

fn write_show_status(value: Option<u32>) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            LANG_BAR_PATH,
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        registry_error(status)?;
        let result = match value {
            Some(value) => set_dword(key, w!("ShowStatus"), value),
            None => {
                let status = RegDeleteValueW(key, w!("ShowStatus"));
                if status == ERROR_FILE_NOT_FOUND {
                    Ok(())
                } else {
                    registry_error(status)
                }
            }
        };
        let _ = RegCloseKey(key);
        result
    }
}

fn read_current_state() -> Result<IndicatorState> {
    let (legacy_language_bar, legacy_switching_mode) = read_language_bar_options()?;
    Ok(IndicatorState {
        legacy_language_bar,
        legacy_switching_mode,
        show_status: read_show_status()?,
    })
}

fn apply_state(state: IndicatorState) -> Result<()> {
    set_language_bar_options(state.legacy_language_bar, state.legacy_switching_mode)?;
    write_show_status(state.show_status)
}

pub(crate) fn restore() {
    let _ = restore_result();
}

fn restore_result() -> Result<()> {
    let Some(backup) = load_backup()? else {
        return Ok(());
    };
    let current = read_current_state()?;
    let checkpoint = restoration_backup(&backup, &current);
    if checkpoint.complete != backup.complete {
        save_backup(&checkpoint)?;
    }
    let recovered = recovery_state(
        &checkpoint.original,
        &checkpoint.applied,
        &current,
        checkpoint.complete,
    );
    if recovered != current {
        apply_state(recovered)?;
    }
    clear_backup()
}

pub(crate) fn configure(requested: bool, tray_ready: bool) {
    let _ = configure_result(requested, tray_ready);
}

fn configure_result(requested: bool, tray_ready: bool) -> Result<()> {
    if let Some(backup) = load_backup()? {
        if !should_hide(requested, tray_ready) || !backup.complete {
            restore_result()?;
        }
    }
    if !should_hide(requested, tray_ready) || load_backup()?.is_some() {
        return Ok(());
    }

    let original = read_current_state()?;
    let applied = IndicatorState {
        legacy_language_bar: true,
        legacy_switching_mode: original.legacy_switching_mode,
        show_status: Some(3),
    };
    save_backup(&Backup {
        original,
        applied,
        complete: false,
    })?;

    let result = (|| {
        apply_state(applied)?;
        if read_current_state()? != applied {
            return Err(Error::from_win32());
        }
        save_backup(&Backup {
            original,
            applied,
            complete: true,
        })
    })();

    if result.is_err() {
        let _ = restore_result();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{
        decode_backup, encode_backup, parse_language_bar_output, recovery_state,
        restoration_backup, run_powershell, should_hide, Backup, IndicatorState,
    };

    fn state(legacy: bool, switching: bool, show_status: Option<u32>) -> IndicatorState {
        IndicatorState {
            legacy_language_bar: legacy,
            legacy_switching_mode: switching,
            show_status,
        }
    }

    #[test]
    fn complete_transaction_restores_exact_applied_state() {
        let original = state(false, true, Some(4));
        let applied = state(true, true, Some(3));

        let recovered = recovery_state(&original, &applied, &applied, true);

        assert_eq!(recovered, original);
    }

    #[test]
    fn complete_transaction_preserves_external_changes() {
        let original = state(false, false, Some(4));
        let applied = state(true, false, Some(3));
        let current = state(true, true, Some(3));

        let recovered = recovery_state(&original, &applied, &current, true);

        assert_eq!(recovered, current);
    }

    #[test]
    fn incomplete_transaction_reverts_caps_switch_values() {
        let original = state(false, true, Some(4));
        let applied = state(true, true, Some(3));

        let recovered = recovery_state(&original, &applied, &applied, false);

        assert_eq!(recovered, original);
    }

    #[test]
    fn recovery_restores_absent_show_status() {
        let original = state(false, false, None);
        let applied = state(true, false, Some(3));

        let recovered = recovery_state(&original, &applied, &applied, false);

        assert_eq!(recovered.show_status, None);
    }

    #[test]
    fn incomplete_recovery_preserves_external_values() {
        let original = state(false, true, Some(0));
        let applied = state(true, true, Some(3));
        let current = state(true, false, Some(4));

        let recovered = recovery_state(&original, &applied, &current, false);

        assert_eq!(recovered, state(false, false, Some(4)));
    }

    #[test]
    fn parse_language_bar_output_reads_both_modes() {
        assert_eq!(parse_language_bar_output("1;0\r\n").unwrap(), (true, false));
        assert_eq!(parse_language_bar_output(" 0;1 \n").unwrap(), (false, true));
    }

    #[test]
    fn parse_language_bar_output_rejects_invalid_fields() {
        for output in ["", "2;0", "1;0;1", "true;false", "1"] {
            assert!(
                parse_language_bar_output(output).is_err(),
                "accepted {output:?}"
            );
        }
    }

    #[test]
    fn hide_requires_requested_and_ready_tray() {
        assert!(!should_hide(false, false));
        assert!(!should_hide(false, true));
        assert!(!should_hide(true, false));
        assert!(should_hide(true, true));
    }

    #[test]
    fn backup_encoding_round_trip() {
        let backup = Backup {
            original: state(false, true, None),
            applied: state(true, true, Some(3)),
            complete: true,
        };

        assert_eq!(decode_backup(&encode_backup(&backup)), Some(backup));
    }

    #[test]
    fn malformed_backup_encoding_is_rejected() {
        assert_eq!(decode_backup(&[0; 12]), None);
    }

    #[test]
    fn complete_restore_enters_incomplete_checkpoint() {
        let backup = Backup {
            original: state(false, true, Some(4)),
            applied: state(true, true, Some(3)),
            complete: true,
        };

        let checkpoint = restoration_backup(&backup, &backup.applied);

        assert!(!checkpoint.complete);
    }

    #[test]
    fn powershell_non_terminating_error_is_failure() {
        assert!(run_powershell("Write-Error 'simulated'").is_err());
    }
}
