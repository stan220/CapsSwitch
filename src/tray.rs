use std::cell::RefCell;
use windows::core::{w, Error, Result, GUID, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, FillRect, GetDC, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CENTER, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_SEMIBOLD, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICONDATAW_0, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    GetSystemMetrics, RegisterClassW, RegisterWindowMessageW, HICON, ICONINFO, SM_CXSMICON,
    SM_CYSMICON, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

const TRAY_CALLBACK: u32 = 0x8001;
const ICON_GUID: GUID = GUID::from_u128(0x6dd2b279_d70c_4f35_a69f_3f535cd9887b);

struct Tray {
    window: HWND,
    icon: HICON,
    language: String,
    taskbar_created: u32,
    added: bool,
}

impl Default for Tray {
    fn default() -> Self {
        Self {
            window: HWND::default(),
            icon: HICON::default(),
            language: String::new(),
            taskbar_created: 0,
            added: false,
        }
    }
}

thread_local! {
    static TRAY: RefCell<Tray> = RefCell::new(Tray::default());
}

fn notification_data(window: HWND, icon: HICON, language: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_GUID,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: icon,
        Anonymous: NOTIFYICONDATAW_0 {
            uVersion: NOTIFYICON_VERSION_4,
        },
        guidItem: ICON_GUID,
        ..Default::default()
    };

    let tooltip = format!("CapsSwitch: {language}");
    let wide: Vec<u16> = tooltip.encode_utf16().take(data.szTip.len() - 1).collect();
    data.szTip[..wide.len()].copy_from_slice(&wide);
    data
}

fn add_icon() -> Result<()> {
    let (window, icon, language) = TRAY.with(|tray| {
        let tray = tray.borrow();
        (tray.window, tray.icon, tray.language.clone())
    });

    let data = notification_data(window, icon, &language);
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            return Err(Error::from_win32());
        }
        if !Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool() {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            return Err(Error::from_win32());
        }
    }

    TRAY.with(|tray| tray.borrow_mut().added = true);
    Ok(())
}

pub(crate) fn create() -> Result<()> {
    if TRAY.with(|tray| !tray.borrow().window.0.is_null()) {
        return Ok(());
    }

    let icon = render_icon("??")?;
    let window = unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(tray_window_proc),
            hInstance: HINSTANCE(instance.0),
            lpszClassName: w!("CapsSwitchTray"),
            ..Default::default()
        };

        if RegisterClassW(&class) == 0 {
            return Err(Error::from_win32());
        }

        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("CapsSwitchTray"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )?
    };
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    if taskbar_created == 0 {
        unsafe {
            let _ = DestroyWindow(window);
            let _ = DestroyIcon(icon);
        }
        return Err(Error::from_win32());
    }

    TRAY.with(|tray| {
        let mut tray = tray.borrow_mut();
        tray.window = window;
        tray.icon = icon;
        tray.language = String::from("??");
        tray.taskbar_created = taskbar_created;
    });

    if let Err(error) = add_icon() {
        destroy();
        return Err(error);
    }

    Ok(())
}

pub(crate) fn refresh(language: &str) {
    let (window, previous, added) = TRAY.with(|tray| {
        let tray = tray.borrow();
        (tray.window, tray.icon, tray.added)
    });
    if window.0.is_null() || !added {
        return;
    }
    if TRAY.with(|tray| tray.borrow().language == language) {
        return;
    }

    let Ok(icon) = render_icon(language) else {
        return;
    };
    let data = notification_data(window, icon, language);
    let updated = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() };
    if !updated {
        unsafe {
            let _ = DestroyIcon(icon);
        }
        return;
    }

    TRAY.with(|tray| {
        let mut tray = tray.borrow_mut();
        tray.icon = icon;
        tray.language = language.to_string();
    });
    unsafe {
        let _ = DestroyIcon(previous);
    }
}

pub(crate) fn destroy() {
    let tray = TRAY.with(|tray| std::mem::take(&mut *tray.borrow_mut()));
    if tray.window.0.is_null() {
        return;
    }

    unsafe {
        if tray.added {
            let mut data = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: tray.window,
                uFlags: NIF_GUID,
                guidItem: ICON_GUID,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &mut data);
        }
        if !tray.icon.0.is_null() {
            let _ = DestroyIcon(tray.icon);
        }
        let _ = DestroyWindow(tray.window);
    }
}

fn render_icon(language: &str) -> Result<HICON> {
    unsafe {
        let width = GetSystemMetrics(SM_CXSMICON);
        let height = GetSystemMetrics(SM_CYSMICON);
        let screen = GetDC(None);
        let color_dc = CreateCompatibleDC(screen);
        let mask_dc = CreateCompatibleDC(screen);
        let color = CreateCompatibleBitmap(screen, width, height);
        let mask = CreateBitmap(width, height, 1, 1, None);
        if color_dc.0.is_null() || mask_dc.0.is_null() || color.0.is_null() || mask.0.is_null() {
            if !color.0.is_null() {
                let _ = DeleteObject(color);
            }
            if !mask.0.is_null() {
                let _ = DeleteObject(mask);
            }
            if !color_dc.0.is_null() {
                let _ = DeleteDC(color_dc);
            }
            if !mask_dc.0.is_null() {
                let _ = DeleteDC(mask_dc);
            }
            ReleaseDC(None, screen);
            return Err(Error::from_win32());
        }

        let previous_color = SelectObject(color_dc, color);
        let previous_mask = SelectObject(mask_dc, mask);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let background = crate::windows_accent_color();
        let background_brush = CreateSolidBrush(background);
        FillRect(color_dc, &rect, background_brush);
        let mask_brush = CreateSolidBrush(COLORREF(0));
        FillRect(mask_dc, &rect, mask_brush);

        let font = CreateFontW(
            -height / 2,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Segoe UI"),
        );
        let previous_font = SelectObject(color_dc, font);
        SetBkMode(color_dc, TRANSPARENT);
        SetTextColor(color_dc, crate::contrasting_text_color(background));
        let mut text: Vec<u16> = language.encode_utf16().collect();
        DrawTextW(
            color_dc,
            &mut text,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let info = ICONINFO {
            fIcon: BOOL(1),
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        };
        let icon = CreateIconIndirect(&info);

        SelectObject(color_dc, previous_font);
        SelectObject(color_dc, previous_color);
        SelectObject(mask_dc, previous_mask);
        let _ = DeleteObject(font);
        let _ = DeleteObject(background_brush);
        let _ = DeleteObject(mask_brush);
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        let _ = DeleteDC(color_dc);
        let _ = DeleteDC(mask_dc);
        ReleaseDC(None, screen);

        icon
    }
}

unsafe extern "system" fn tray_window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TRAY.with(|tray| tray.borrow().taskbar_created);
    if taskbar_created != 0 && message == taskbar_created {
        TRAY.with(|tray| tray.borrow_mut().added = false);
        let _ = add_icon();
        return LRESULT(0);
    }

    DefWindowProcW(window, message, wparam, lparam)
}
