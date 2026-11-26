use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_SAM_FLAGS, REG_VALUE_TYPE,
};

const BACKUP_PATH: PCWSTR = w!("Software\\CapsSwitch\\SystemIndicator");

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

fn registry_error(status: WIN32_ERROR) -> Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(Error::from_win32())
    }
}

fn open_backup_key(access: REG_SAM_FLAGS) -> Result<HKEY> {
    unsafe {
        let mut key = HKEY::default();
        let status = RegOpenKeyExW(HKEY_CURRENT_USER, BACKUP_PATH, 0, access, &mut key);
        registry_error(status)?;
        Ok(key)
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

fn required_dword(key: HKEY, name: PCWSTR) -> Result<u32> {
    read_dword(key, name)?.ok_or_else(Error::from_win32)
}

fn required_bool(key: HKEY, name: PCWSTR) -> Result<bool> {
    Ok(required_dword(key, name)? != 0)
}

fn load_backup() -> Result<Option<Backup>> {
    let key = match open_backup_key(KEY_READ) {
        Ok(key) => key,
        Err(_) => return Ok(None),
    };

    let backup = (|| {
        let read_state = |prefix: &str| -> Result<IndicatorState> {
            let name = |suffix: &str| {
                let value = format!("{prefix}{suffix}\0");
                value.encode_utf16().collect::<Vec<u16>>()
            };
            let show_status_exists = required_bool(key, PCWSTR(name("ShowStatusExists").as_ptr()))?;
            Ok(IndicatorState {
                legacy_language_bar: required_bool(key, PCWSTR(name("Legacy").as_ptr()))?,
                legacy_switching_mode: required_bool(key, PCWSTR(name("Switching").as_ptr()))?,
                show_status: if show_status_exists {
                    Some(required_dword(key, PCWSTR(name("ShowStatus").as_ptr()))?)
                } else {
                    None
                },
            })
        };

        Ok(Some(Backup {
            original: read_state("Original")?,
            applied: read_state("Applied")?,
            complete: required_bool(key, w!("Complete"))?,
        }))
    })();
    unsafe {
        let _ = RegCloseKey(key);
    }
    backup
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

        let result = (|| {
            for (prefix, state) in [("Original", backup.original), ("Applied", backup.applied)] {
                let name = |suffix: &str| {
                    let value = format!("{prefix}{suffix}\0");
                    value.encode_utf16().collect::<Vec<u16>>()
                };
                set_dword(
                    key,
                    PCWSTR(name("Legacy").as_ptr()),
                    state.legacy_language_bar.into(),
                )?;
                set_dword(
                    key,
                    PCWSTR(name("Switching").as_ptr()),
                    state.legacy_switching_mode.into(),
                )?;
                set_dword(
                    key,
                    PCWSTR(name("ShowStatusExists").as_ptr()),
                    state.show_status.is_some().into(),
                )?;
                set_dword(
                    key,
                    PCWSTR(name("ShowStatus").as_ptr()),
                    state.show_status.unwrap_or(0),
                )?;
            }
            set_dword(key, w!("Complete"), backup.complete.into())
        })();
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

#[cfg(test)]
mod tests {
    use super::{recovery_state, IndicatorState};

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
}
