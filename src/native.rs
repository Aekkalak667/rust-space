use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;
use std::time::Duration;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::{
    GetScaleFactorForMonitor, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, PWSTR, Result, w};

use crate::{
    hotkey::Hotkey,
    panel_model::{Rect, panel_bounds},
};

const HOST_CLASS: PCWSTR = w!("RustSpaceWindowHost");
const INSTANCE_NAME: PCWSTR = w!("Local\\RustSpace.Instance");
const TRAY_MESSAGE: u32 = WM_APP + 1;
const REOPEN_MESSAGE: u32 = WM_APP + 2;
const TRAY_ID: u32 = 1;
const FIRST_HOTKEY_ID: i32 = 1;
const SECOND_HOTKEY_ID: i32 = 2;
const TRAY_RETRY_TIMER: usize = 2;
const TRAY_KEY_SELECT: u32 = NIN_SELECT | 1;

#[derive(Clone, Copy)]
pub(crate) enum Event {
    Toggle,
    Show,
    TaskbarCreated,
    Quit,
}

struct HostState {
    hwnd: HWND,
    icon: HICON,
    taskbar_created: u32,
    tray_v4: bool,
    hotkey: Option<(i32, Hotkey)>,
    send: fn(Event),
}

thread_local! {
    static HOST: RefCell<Option<HostState>> = const { RefCell::new(None) };
}

pub(crate) struct Instance(HANDLE);

impl Instance {
    pub(crate) fn acquire() -> Result<Option<Self>> {
        let mutex = Self(unsafe { CreateMutexW(None, false, INSTANCE_NAME)? });
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Ok(Some(mutex));
        }
        // The first process may still be constructing its message window.
        for _ in 0..30 {
            if let Ok(window) = unsafe { FindWindowW(HOST_CLASS, PCWSTR::null()) } {
                unsafe {
                    let mut pid = 0;
                    GetWindowThreadProcessId(window, Some(&mut pid));
                    if pid != 0 {
                        let _ = AllowSetForegroundWindow(pid);
                    }
                    PostMessageW(Some(window), REOPEN_MESSAGE, WPARAM(0), LPARAM(0))?;
                }
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        Err(Error::new(
            windows::Win32::Foundation::E_FAIL,
            "Rust Space is still starting",
        ))
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub(crate) struct Host {
    hwnd: HWND,
    pub(crate) hotkey_available: bool,
}

impl Host {
    pub(crate) fn create(send: fn(Event), shortcut: Hotkey) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: HOST_CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                HOST_CLASS,
                w!("Rust Space controls"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )?;
            let icon = match tray_icon() {
                Ok(icon) => icon,
                Err(error) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(error);
                }
            };
            let hotkey = register_shortcut(hwnd, FIRST_HOTKEY_ID, shortcut);
            HOST.with_borrow_mut(|state| {
                *state = Some(HostState {
                    hwnd,
                    icon,
                    taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                    tray_v4: false,
                    hotkey,
                    send,
                });
            });
            install_tray_icon();
            Ok(Self {
                hwnd,
                hotkey_available: hotkey.is_some(),
            })
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(state) = HOST.with_borrow_mut(Option::take) {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TRAY_RETRY_TIMER);
                let _ = Shell_NotifyIconW(NIM_DELETE, &notification(&state));
                if let Some((id, _)) = state.hotkey {
                    let _ = UnregisterHotKey(Some(self.hwnd), id);
                }
                let _ = DestroyIcon(state.icon);
            }
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn register_shortcut(hwnd: HWND, id: i32, shortcut: Hotkey) -> Option<(i32, Hotkey)> {
    unsafe {
        RegisterHotKey(
            Some(hwnd),
            id,
            shortcut.modifiers | MOD_NOREPEAT,
            u32::from(shortcut.key),
        )
        .ok()
        .map(|()| (id, shortcut))
    }
}

pub(crate) fn replace_hotkey(shortcut: Hotkey) -> bool {
    let changed = HOST.with_borrow_mut(|state| {
        let Some(state) = state else { return false };
        if state.hotkey.is_some_and(|(_, current)| current == shortcut) {
            return true;
        }
        let next = if state.hotkey.is_some_and(|(id, _)| id == FIRST_HOTKEY_ID) {
            SECOND_HOTKEY_ID
        } else {
            FIRST_HOTKEY_ID
        };
        let Some(registration) = register_shortcut(state.hwnd, next, shortcut) else {
            return false;
        };
        if let Some((previous, _)) = state.hotkey.replace(registration) {
            unsafe {
                let _ = UnregisterHotKey(Some(state.hwnd), previous);
            }
        }
        true
    });
    if changed {
        install_tray_icon();
    }
    changed
}

fn tray_icon() -> Result<HICON> {
    const SIZE: usize = 32;
    let source = image::load_from_memory(include_bytes!("../ui/assets/rust-space.png"))
        .map_err(|error| Error::new(windows::Win32::Foundation::E_FAIL, error.to_string()))?;
    let source = source
        .resize_exact(
            SIZE as u32,
            SIZE as u32,
            image::imageops::FilterType::Triangle,
        )
        .into_rgba8();
    let mut mask = [0xff_u8; SIZE * SIZE / 8];
    let mut pixels = [0_u8; SIZE * SIZE * 4];
    for (x, y, pixel) in source.enumerate_pixels() {
        let [red, green, blue, alpha] = pixel.0;
        if alpha == 0 {
            continue;
        }
        let (x, y) = (x as usize, y as usize);
        let offset = (y * SIZE + x) * 4;
        pixels[offset..offset + 4].copy_from_slice(&[blue, green, red, alpha]);
        mask[y * (SIZE / 8) + x / 8] &= !(0x80 >> (x % 8));
    }
    unsafe {
        CreateIcon(
            None,
            SIZE as i32,
            SIZE as i32,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr(),
        )
    }
}

fn notification(state: &HostState) -> NOTIFYICONDATAW {
    let mut info = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: state.hwnd,
        uID: TRAY_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: TRAY_MESSAGE,
        hIcon: state.icon,
        ..Default::default()
    };
    let tip = state.hotkey.map_or_else(
        || "Rust Space".into(),
        |(_, hotkey)| format!("Rust Space ({hotkey})"),
    );
    for (slot, ch) in info.szTip.iter_mut().zip(tip.encode_utf16()) {
        *slot = ch;
    }
    info
}

fn install_tray_icon() {
    let Some(mut info) = HOST.with_borrow(|state| state.as_ref().map(notification)) else {
        return;
    };
    let version_four = unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &info).as_bool()
            && !Shell_NotifyIconW(NIM_MODIFY, &info).as_bool()
        {
            // Explorer may broadcast TaskbarCreated before it can receive an icon.
            SetTimer(Some(info.hWnd), TRAY_RETRY_TIMER, 1500, None);
            return;
        }
        let _ = KillTimer(Some(info.hWnd), TRAY_RETRY_TIMER);
        info.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &info).as_bool()
    };
    HOST.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.tray_v4 = version_four;
        }
    });
}

fn tray_menu(hwnd: HWND, hotkey_available: bool) -> Option<Event> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("เปิดหรือซ่อน Rust Space"));
        if !hotkey_available {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                w!("คีย์ลัดเปิดและซ่อนไม่พร้อมใช้งาน"),
            );
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("ออกจากโปรแกรม"));
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match command.0 {
            1 => Some(Event::Toggle),
            2 => Some(Event::Quit),
            _ => None,
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = HOST.with_borrow(|state| {
        state.as_ref().map(|s| {
            (
                s.taskbar_created,
                s.tray_v4,
                s.hotkey.map(|(id, _)| id),
                s.send,
            )
        })
    });
    if let Some((taskbar_created, tray_v4, hotkey_id, send)) = state {
        let event = match message {
            WM_HOTKEY if hotkey_id.is_some_and(|id| wparam.0 == id as usize) => Some(Event::Toggle),
            WM_TIMER if wparam.0 == TRAY_RETRY_TIMER => {
                install_tray_icon();
                None
            }
            REOPEN_MESSAGE => Some(Event::Show),
            WM_CLOSE => Some(Event::Quit),
            TRAY_MESSAGE => match ((lparam.0 as u32) & 0xffff, tray_v4) {
                (NIN_SELECT | TRAY_KEY_SELECT, true) | (WM_LBUTTONUP, false) => Some(Event::Toggle),
                (WM_CONTEXTMENU, true) | (WM_RBUTTONUP, false) => {
                    tray_menu(hwnd, hotkey_id.is_some())
                }
                _ => None,
            },
            _ if taskbar_created != 0 && taskbar_created == message => {
                install_tray_icon();
                Some(Event::TaskbarCreated)
            }
            _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        };
        if let Some(event) = event {
            send(event);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

pub(crate) fn setup_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub(crate) fn choose_wallpaper(
    window: &slint::Window,
    english: bool,
) -> std::io::Result<Option<PathBuf>> {
    let provider = window.window_handle();
    let handle = provider
        .window_handle()
        .ok()
        .and_then(|raw| match raw.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
            _ => None,
        })
        .unwrap_or_default();
    let mut path = vec![0u16; 32_768];
    let mut options = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: handle,
        lpstrFilter: w!("JPEG, PNG, WebP\0*.jpg;*.jpeg;*.png;*.webp\0"),
        lpstrTitle: if english {
            w!("Choose a wallpaper")
        } else {
            w!("เลือกภาพวอลเปเปอร์")
        },
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut options).as_bool() } {
        let length = path
            .iter()
            .position(|&character| character == 0)
            .unwrap_or(path.len());
        return Ok(Some(PathBuf::from(OsString::from_wide(&path[..length]))));
    }
    let error = unsafe { CommDlgExtendedError() };
    if error.0 == 0 {
        Ok(None)
    } else {
        Err(std::io::Error::other(format!(
            "Wallpaper file picker error {}",
            error.0
        )))
    }
}

pub(crate) fn pointer_panel_rect(dimensions: (i32, i32)) -> Option<Rect> {
    unsafe {
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor).ok()?;
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut monitor_info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut monitor_info).ok().ok()?;
        let work = monitor_info.rcWork;
        Some(panel_bounds(
            Rect {
                x: work.left,
                y: work.top,
                width: work.right - work.left,
                height: work.bottom - work.top,
            },
            dimensions,
            GetScaleFactorForMonitor(monitor).map_or(100, |factor| factor.0.max(100)),
        ))
    }
}

pub(crate) fn present(window: &slint::Window, bounds: Option<Rect>) {
    let provider = window.window_handle();
    let Ok(raw) = provider.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = raw.as_raw() else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let tool_style = (style & !(WS_EX_APPWINDOW.0 as isize)) | WS_EX_TOOLWINDOW.0 as isize;
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, tool_style);
        let flags = SWP_FRAMECHANGED | SWP_NOACTIVATE;
        let _ = match bounds {
            Some(rect) => SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                flags,
            ),
            None => SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                flags | SWP_NOMOVE | SWP_NOSIZE,
            ),
        };
        let _ = SetForegroundWindow(hwnd);
    }
}

pub(crate) fn animations_enabled() -> bool {
    let mut enabled = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(ptr::from_mut(&mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    enabled.as_bool()
}

pub(crate) fn startup_error(detail: &str) {
    eprintln!("{detail}");
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(detail),
            w!("Rust Space"),
            MB_OK | MB_ICONERROR,
        );
    }
}
