use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle as StdOwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS,
    GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0,
    WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::RevokeDragDrop;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, SetEvent,
    WaitForMultipleObjects,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, ReleaseCapture, UnregisterHotKey,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    DROPFILES, DragAcceptFiles, DragFinish, DragQueryFileW, FOLDERID_Desktop,
    FOLDERID_LocalAppData, FOLDERID_PublicDesktop, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FileOpenDialog, GetScaleFactorForMonitor, HDROP, IFileOpenDialog,
    KF_FLAG_DEFAULT, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, SHGetKnownFolderPath,
    SIGDN_FILESYSPATH, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, GUID, HRESULT, HSTRING, PCWSTR, PWSTR, Result, w};

use crate::{
    hotkey::Hotkey,
    panel_model::{Rect, panel_bounds},
};

const HOST_CLASS: PCWSTR = w!("RustSpaceWindowHost");
const INSTANCE_NAME: PCWSTR = w!("Local\\RustSpace.Instance");
const REOPEN_MESSAGE_NAME: PCWSTR = w!("RustSpace.Reopen");
const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("RustSpace");
const APP_REG_SUBKEY: PCWSTR = w!("Software\\Rust Space");
const INSTALLER_REG_SUBKEY: PCWSTR = w!("Software\\Rust Space\\Installer");
const HIDDEN_ICONS_MARKER_VALUE: PCWSTR = w!("DesktopIconsHiddenByApp");
const PENDING_HIDE_DESKTOP_ICONS_VALUE: PCWSTR = w!("PendingHideDesktopIcons");
const EXPLORER_TOGGLE_DESKTOP_ICONS: usize = 0x7402;
const TRAY_MESSAGE: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;
const FIRST_HOTKEY_ID: i32 = 1;
const SECOND_HOTKEY_ID: i32 = 2;
const TRAY_RETRY_TIMER: usize = 2;
const TRAY_KEY_SELECT: u32 = NIN_SELECT | 1;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;

#[derive(Clone)]
pub(crate) enum Event {
    Toggle,
    Show,
    TaskbarCreated,
    Quit,
    Deactivated,
    OpenSettings,
    Refresh,
    ToggleDesktopIcons,
    FilesDropped(Vec<PathBuf>),
}

struct HostState {
    hwnd: HWND,
    icon: HICON,
    reopen_message: u32,
    taskbar_created: u32,
    tray_v4: bool,
    english: bool,
    hide_desktop_icons: bool,
    hotkey: Option<(i32, Hotkey)>,
    send: fn(Event),
}

thread_local! {
    static HOST: RefCell<Option<HostState>> = const { RefCell::new(None) };
    static PANEL_HOOK: RefCell<Option<(HWND, WNDPROC)>> = const { RefCell::new(None) };
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn reopen_message() -> u32 {
    unsafe { RegisterWindowMessageW(REOPEN_MESSAGE_NAME) }
}

fn process_matches_current_exe(pid: u32) -> bool {
    let Ok(current) = std::env::current_exe() else {
        return false;
    };
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let _guard = OwnedHandle(handle);
    let mut buffer = vec![0u16; 4096];
    let mut len = buffer.len() as u32;
    if unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }
    .is_err()
    {
        return false;
    }
    let target = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
    if let (Ok(left), Ok(right)) = (
        std::fs::canonicalize(&current),
        std::fs::canonicalize(&target),
    ) {
        return left == right;
    }
    let normalize = |path: &PathBuf| {
        let text = path.to_string_lossy();
        text.strip_prefix(r"\\?\")
            .unwrap_or(&text)
            .to_ascii_lowercase()
    };
    normalize(&current) == normalize(&target)
}

pub(crate) fn harden_dll_search() {
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

pub(crate) struct Instance(HANDLE);

impl Instance {
    pub(crate) fn acquire() -> Result<Option<Self>> {
        let mutex = Self(unsafe { CreateMutexW(None, false, INSTANCE_NAME)? });
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Ok(Some(mutex));
        }
        let reopen = reopen_message();
        // The first process may still be constructing its message window.
        for _ in 0..30 {
            if let Ok(window) = unsafe { FindWindowW(HOST_CLASS, PCWSTR::null()) } {
                let mut pid = 0u32;
                unsafe {
                    GetWindowThreadProcessId(window, Some(&mut pid));
                }
                if pid != 0 && process_matches_current_exe(pid) {
                    if reopen == 0 {
                        return Err(Error::from_thread());
                    }
                    unsafe {
                        let _ = AllowSetForegroundWindow(pid);
                        PostMessageW(Some(window), reopen, WPARAM(0), LPARAM(0))?;
                    }
                    return Ok(None);
                }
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
            let hwnd = match CreateWindowExW(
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
            ) {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    let _ = UnregisterClassW(HOST_CLASS, Some(instance));
                    return Err(error);
                }
            };
            let icon = match tray_icon() {
                Ok(icon) => icon,
                Err(error) => {
                    let _ = DestroyWindow(hwnd);
                    let _ = UnregisterClassW(HOST_CLASS, Some(instance));
                    return Err(error);
                }
            };
            let hotkey = register_shortcut(hwnd, FIRST_HOTKEY_ID, shortcut);
            HOST.with_borrow_mut(|state| {
                *state = Some(HostState {
                    hwnd,
                    icon,
                    reopen_message: reopen_message(),
                    taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                    tray_v4: false,
                    english: false,
                    hide_desktop_icons: false,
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
        restore_windows_desktop_icons_if_hidden_by_app();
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
            if let Ok(instance) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(HOST_CLASS, Some(instance.into()));
            }
        }
    }
}

pub(crate) fn set_tray_language(english: bool) {
    HOST.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.english = english;
        }
    });
}

pub(crate) fn set_tray_desktop_icons_hidden(hidden: bool) {
    HOST.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.hide_desktop_icons = hidden;
        }
    });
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
    for (slot, ch) in info.szTip[..127].iter_mut().zip(tip.encode_utf16()) {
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

fn tray_menu(
    hwnd: HWND,
    hotkey_available: bool,
    english: bool,
    hide_desktop_icons: bool,
) -> Option<Event> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            1,
            if english {
                w!("Show or hide Rust Space")
            } else {
                w!("เปิดหรือซ่อน Rust Space")
            },
        );
        if !hotkey_available {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                if english {
                    w!("Global shortcut unavailable")
                } else {
                    w!("คีย์ลัดเปิดและซ่อนไม่พร้อมใช้งาน")
                },
            );
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            3,
            if english {
                w!("Refresh")
            } else {
                w!("รีเฟรช")
            },
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING
                | if hide_desktop_icons {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            5,
            if english {
                w!("Hide Windows desktop icons")
            } else {
                w!("ซ่อนไอคอนหน้าจอ Windows")
            },
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            4,
            if english {
                w!("Settings")
            } else {
                w!("ตั้งค่า")
            },
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            2,
            if english {
                w!("Quit")
            } else {
                w!("ออกจากโปรแกรม")
            },
        );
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
            3 => Some(Event::Refresh),
            4 => Some(Event::OpenSettings),
            5 => Some(Event::ToggleDesktopIcons),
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
                s.reopen_message,
                s.taskbar_created,
                s.tray_v4,
                s.english,
                s.hide_desktop_icons,
                s.hotkey.map(|(id, _)| id),
                s.send,
            )
        })
    });
    if let Some((
        reopen_message,
        taskbar_created,
        tray_v4,
        english,
        hide_desktop_icons,
        hotkey_id,
        send,
    )) = state
    {
        let event = match message {
            WM_HOTKEY if hotkey_id.is_some_and(|id| wparam.0 == id as usize) => Some(Event::Toggle),
            WM_TIMER if wparam.0 == TRAY_RETRY_TIMER => {
                install_tray_icon();
                None
            }
            WM_CLOSE => Some(Event::Quit),
            WM_ENDSESSION if wparam.0 != 0 => {
                restore_windows_desktop_icons_if_hidden_by_app();
                Some(Event::Quit)
            }
            TRAY_MESSAGE => match ((lparam.0 as u32) & 0xffff, tray_v4) {
                (NIN_SELECT | TRAY_KEY_SELECT, true) | (WM_LBUTTONUP, false) => Some(Event::Toggle),
                (WM_CONTEXTMENU, true) | (WM_RBUTTONUP, false) => {
                    tray_menu(hwnd, hotkey_id.is_some(), english, hide_desktop_icons)
                }
                _ => None,
            },
            _ if reopen_message != 0 && reopen_message == message => Some(Event::Show),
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

unsafe extern "system" fn panel_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_DROPFILES {
        let hdrop = HDROP(wparam.0 as _);
        let paths = extract_dropped_files(hdrop);
        unsafe {
            DragFinish(hdrop);
        }
        if !paths.is_empty() {
            let send = HOST.with_borrow(|state| state.as_ref().map(|s| s.send));
            if let Some(send) = send {
                send(Event::FilesDropped(paths));
            }
        }
        return LRESULT(0);
    }
    if message == WM_ACTIVATE && (wparam.0 & 0xffff) == WA_INACTIVE as usize {
        let send = HOST.with_borrow(|state| state.as_ref().map(|s| s.send));
        if let Some(send) = send {
            send(Event::Deactivated);
        }
    }
    let previous = PANEL_HOOK.with_borrow(|slot| {
        slot.filter(|(hooked, _)| *hooked == hwnd)
            .and_then(|(_, proc)| proc)
    });
    if message == WM_NCDESTROY {
        PANEL_HOOK.with_borrow_mut(|slot| {
            if slot.is_some_and(|(hooked, _)| hooked == hwnd) {
                *slot = None;
            }
        });
    }
    match previous {
        Some(proc) => unsafe { CallWindowProcW(Some(proc), hwnd, message, wparam, lparam) },
        None => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn window_hwnd(window: &slint::Window) -> Option<HWND> {
    let provider = window.window_handle();
    let raw = provider.window_handle().ok()?;
    match raw.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

pub(crate) fn attach_focus_loss_hook(window: &slint::Window) {
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    PANEL_HOOK.with_borrow_mut(|slot| {
        if slot.is_some_and(|(hooked, _)| hooked == hwnd) {
            return;
        }
        let previous = unsafe {
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, panel_window_proc as *const () as isize)
        };
        if previous != 0 {
            let prev_proc: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(previous) };
            *slot = Some((hwnd, prev_proc));
            unsafe {
                // Revoke winit's default OLE drop target so Explorer delivers WM_DROPFILES directly.
                let _ = RevokeDragDrop(hwnd);
                DragAcceptFiles(hwnd, true);
            }
        }
    });
}

pub(crate) fn release_capture() {
    unsafe {
        let _ = ReleaseCapture();
    }
}

pub(crate) fn lower_window(window: &slint::Window) {
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub(crate) fn setup_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn known_folder_dir(folder_id: &GUID) -> Option<PathBuf> {
    unsafe {
        SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None)
            .ok()
            .and_then(|raw| {
                if raw.is_null() {
                    return None;
                }
                let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
                CoTaskMemFree(Some(raw.0.cast()));
                (!path.as_os_str().is_empty()).then_some(path)
            })
    }
}

pub(crate) fn local_app_data_dir() -> Option<PathBuf> {
    known_folder_dir(&FOLDERID_LocalAppData)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
}

pub(crate) fn user_desktop_dir() -> Option<PathBuf> {
    known_folder_dir(&FOLDERID_Desktop)
}

pub(crate) fn public_desktop_dir() -> Option<PathBuf> {
    known_folder_dir(&FOLDERID_PublicDesktop)
}

pub(crate) fn open_folder_in_explorer(path: &Path) {
    let target = HSTRING::from(path.as_os_str());
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub(crate) fn open_url(url: &str) {
    if !url.starts_with("https://")
        || url
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return;
    }
    let target = HSTRING::from(url);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

struct ChangeHandle(HANDLE);

impl Drop for ChangeHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.0);
        }
    }
}

pub(crate) struct DesktopWatcher {
    stop: Arc<StdOwnedHandle>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl DesktopWatcher {
    pub(crate) fn start(notify: impl Fn() + Send + 'static) -> Option<Self> {
        let mut dirs = Vec::new();
        for candidate in [user_desktop_dir(), public_desktop_dir()]
            .into_iter()
            .flatten()
        {
            if !candidate.is_dir() {
                continue;
            }
            let key = candidate.to_string_lossy().to_ascii_lowercase();
            if !dirs
                .iter()
                .any(|existing: &PathBuf| existing.to_string_lossy().to_ascii_lowercase() == key)
            {
                dirs.push(candidate);
            }
        }
        if dirs.is_empty() {
            return None;
        }
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()).ok()? };
        let stop = Arc::new(unsafe { StdOwnedHandle::from_raw_handle(event.0) });
        let worker_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name("rust-space-desktop-watch".into())
            .spawn(move || {
                const DEBOUNCE: Duration = Duration::from_millis(180);
                const MAX_DEBOUNCE: Duration = Duration::from_millis(600);
                let flags = FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE;
                let mut watchers = Vec::new();
                for dir in dirs {
                    let wide = HSTRING::from(dir.as_os_str());
                    if let Ok(handle) = unsafe { FindFirstChangeNotificationW(&wide, false, flags) }
                        && !handle.is_invalid()
                    {
                        watchers.push(ChangeHandle(handle));
                    }
                }
                if watchers.is_empty() {
                    return;
                }
                let stop_handle = HANDLE(worker_stop.as_raw_handle());
                let mut handles = Vec::with_capacity(watchers.len() + 1);
                handles.push(stop_handle);
                handles.extend(watchers.iter().map(|item| item.0));
                loop {
                    let result = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                    if result == WAIT_OBJECT_0 {
                        break;
                    }
                    let offset = result.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                    if offset == 0 || offset >= handles.len() {
                        break;
                    }
                    if unsafe { FindNextChangeNotification(handles[offset]) }.is_err() {
                        break;
                    }
                    let first_change = Instant::now();
                    let max_deadline = first_change + MAX_DEBOUNCE;
                    let mut deadline = first_change + DEBOUNCE;
                    loop {
                        let now = Instant::now();
                        if now >= deadline {
                            break;
                        }
                        let wait_ms =
                            deadline.saturating_duration_since(now).as_millis().min(180) as u32;
                        let wait = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };
                        if wait == WAIT_OBJECT_0 {
                            return;
                        }
                        if wait == WAIT_TIMEOUT {
                            break;
                        }
                        let next_offset = wait.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                        if next_offset == 0 || next_offset >= handles.len() {
                            return;
                        }
                        if unsafe { FindNextChangeNotification(handles[next_offset]) }.is_err() {
                            return;
                        }
                        deadline = (Instant::now() + DEBOUNCE).min(max_deadline);
                    }
                    notify();
                }
            })
            .ok()?;
        Some(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for DesktopWatcher {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(HANDLE(self.stop.as_raw_handle()));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn set_start_with_windows(enabled: bool) -> std::io::Result<()> {
    if enabled {
        let exe = std::env::current_exe()?;
        let mut wide = Vec::new();
        wide.push(b'"' as u16);
        wide.extend(exe.as_os_str().encode_wide());
        wide.extend("\" --background\0".encode_utf16());
        let bytes =
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
        let mut key = HKEY::default();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN_SUBKEY,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status.0 as i32));
        }
        let _guard = RegKeyGuard(key);
        let status = unsafe { RegSetValueExW(key, RUN_VALUE, None, REG_SZ, Some(bytes)) };
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status.0 as i32));
        }
        Ok(())
    } else {
        let mut key = HKEY::default();
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, None, KEY_SET_VALUE, &mut key) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status.0 as i32));
        }
        let _guard = RegKeyGuard(key);
        let status = unsafe { RegDeleteValueW(key, RUN_VALUE) };
        if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(status.0 as i32))
        }
    }
}

pub(crate) fn start_with_windows_enabled() -> bool {
    let mut key = HKEY::default();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, None, KEY_READ, &mut key) };
    if status != ERROR_SUCCESS {
        return false;
    }
    let _guard = RegKeyGuard(key);
    let mut value_type = REG_VALUE_TYPE(0);
    let mut size = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            RUN_VALUE,
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value_type == REG_SZ && size > 2
}

fn parse_reg_dword_flag(value_type: REG_VALUE_TYPE, data: &[u8]) -> Option<bool> {
    if value_type == REG_DWORD
        && let Ok(bytes) = <[u8; 4]>::try_from(data)
    {
        Some(u32::from_le_bytes(bytes) != 0)
    } else {
        None
    }
}

pub(crate) fn consume_installer_hide_desktop_icons() -> Option<bool> {
    let mut key = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            INSTALLER_REG_SUBKEY,
            None,
            KEY_READ | KEY_SET_VALUE,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let _guard = RegKeyGuard(key);
    let mut value_type = REG_VALUE_TYPE(0);
    let mut data = [0u8; 4];
    let mut size = data.len() as u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            PENDING_HIDE_DESKTOP_ICONS_VALUE,
            None,
            Some(&mut value_type),
            Some(data.as_mut_ptr()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let result = parse_reg_dword_flag(value_type, &data[..(size as usize).min(data.len())]);
    unsafe {
        let _ = RegDeleteValueW(key, PENDING_HIDE_DESKTOP_ICONS_VALUE);
    }
    result
}

fn read_hidden_icons_marker() -> bool {
    let mut key = HKEY::default();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, APP_REG_SUBKEY, None, KEY_READ, &mut key) };
    if status != ERROR_SUCCESS {
        return false;
    }
    let _guard = RegKeyGuard(key);
    let mut value_type = REG_VALUE_TYPE(0);
    let mut data = [0u8; 4];
    let mut size = data.len() as u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            HIDDEN_ICONS_MARKER_VALUE,
            None,
            Some(&mut value_type),
            Some(data.as_mut_ptr()),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value_type == REG_DWORD && size == 4 && u32::from_le_bytes(data) == 1
}

fn write_hidden_icons_marker() -> bool {
    let mut key = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            APP_REG_SUBKEY,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let _guard = RegKeyGuard(key);
    let bytes = 1u32.to_le_bytes();
    unsafe {
        RegSetValueExW(
            key,
            HIDDEN_ICONS_MARKER_VALUE,
            None,
            REG_DWORD,
            Some(&bytes),
        ) == ERROR_SUCCESS
    }
}

fn delete_hidden_icons_marker() {
    let mut key = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            APP_REG_SUBKEY,
            None,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return;
    }
    let _guard = RegKeyGuard(key);
    unsafe {
        let _ = RegDeleteValueW(key, HIDDEN_ICONS_MARKER_VALUE);
    }
}

fn defview_and_listview_in(parent: HWND) -> Option<(HWND, HWND)> {
    if parent.0.is_null() {
        return None;
    }
    unsafe {
        let defview =
            FindWindowExW(Some(parent), None, w!("SHELLDLL_DefView"), PCWSTR::null()).ok()?;
        if defview.0.is_null() {
            return None;
        }
        let listview =
            FindWindowExW(Some(defview), None, w!("SysListView32"), PCWSTR::null()).ok()?;
        (!listview.0.is_null()).then_some((defview, listview))
    }
}

fn find_desktop_defview_and_listview() -> Option<(HWND, HWND)> {
    unsafe {
        if let Some(found) = defview_and_listview_in(GetShellWindow()) {
            return Some(found);
        }
        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null())
            && let Some(found) = defview_and_listview_in(progman)
        {
            return Some(found);
        }

        struct WorkerSearch {
            result: Option<(HWND, HWND)>,
        }

        unsafe extern "system" fn enum_worker_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let search = unsafe { &mut *(lparam.0 as *mut WorkerSearch) };
            let mut class_name = [0u16; 32];
            let len = unsafe { GetClassNameW(hwnd, &mut class_name) } as usize;
            const WORKER_W: [u16; 7] = [
                b'W' as u16,
                b'o' as u16,
                b'r' as u16,
                b'k' as u16,
                b'e' as u16,
                b'r' as u16,
                b'W' as u16,
            ];
            if len == WORKER_W.len()
                && class_name[..len] == WORKER_W
                && let Some(found) = defview_and_listview_in(hwnd)
            {
                search.result = Some(found);
                return BOOL(0);
            }
            BOOL(1)
        }

        let mut search = WorkerSearch { result: None };
        let _ = EnumWindows(
            Some(enum_worker_windows),
            LPARAM(&mut search as *mut WorkerSearch as isize),
        );
        search.result
    }
}

pub(crate) fn set_windows_desktop_icons_hidden(hide: bool) -> bool {
    if !hide {
        restore_windows_desktop_icons_if_hidden_by_app();
        return true;
    }
    let Some((defview, listview)) = find_desktop_defview_and_listview() else {
        return false;
    };
    let visible = unsafe { IsWindowVisible(listview).as_bool() };
    if visible {
        unsafe {
            let _ = SendMessageW(
                defview,
                WM_COMMAND,
                Some(WPARAM(EXPLORER_TOGGLE_DESKTOP_ICONS)),
                Some(LPARAM(0)),
            );
        }
        let now_hidden = !unsafe { IsWindowVisible(listview).as_bool() };
        if now_hidden {
            let _ = write_hidden_icons_marker();
        }
        now_hidden
    } else {
        // Already hidden before our toggle: keep any existing marker as-is without claiming ownership.
        true
    }
}

pub(crate) fn restore_windows_desktop_icons_if_hidden_by_app() {
    if !read_hidden_icons_marker() {
        return;
    }
    let Some((defview, listview)) = find_desktop_defview_and_listview() else {
        return;
    };
    if !unsafe { IsWindowVisible(listview).as_bool() } {
        unsafe {
            let _ = SendMessageW(
                defview,
                WM_COMMAND,
                Some(WPARAM(EXPLORER_TOGGLE_DESKTOP_ICONS)),
                Some(LPARAM(0)),
            );
        }
    }
    delete_hidden_icons_marker();
}

fn open_clipboard_with_retry() -> Option<ClipboardGuard> {
    for attempt in 0..3 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Some(ClipboardGuard);
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    None
}

fn preferred_drop_effect_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

pub(crate) fn copy_text_to_clipboard(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let Some(bytes) = wide.len().checked_mul(std::mem::size_of::<u16>()) else {
        return false;
    };
    let Ok(hmem) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }) else {
        return false;
    };
    let locked = unsafe { GlobalLock(hmem) };
    if locked.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return false;
    }
    unsafe {
        ptr::copy_nonoverlapping(wide.as_ptr(), locked.cast::<u16>(), wide.len());
        let _ = GlobalUnlock(hmem);
    }
    let Some(_clipboard) = open_clipboard_with_retry() else {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return false;
    };
    if unsafe { EmptyClipboard() }.is_err() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return false;
    }
    if unsafe { SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))) }.is_err() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return false;
    }
    true
}

pub(crate) fn copy_files_to_clipboard(paths: &[String], cut: bool) -> bool {
    let mut wide = Vec::new();
    let mut count = 0usize;
    for path in paths {
        if path.is_empty() || path.contains('\0') {
            continue;
        }
        wide.extend(path.encode_utf16());
        wide.push(0);
        count += 1;
    }
    if count == 0 {
        return false;
    }
    wide.push(0);

    let header_size = std::mem::size_of::<DROPFILES>();
    let Some(payload_bytes) = wide.len().checked_mul(std::mem::size_of::<u16>()) else {
        return false;
    };
    let Some(total_bytes) = header_size.checked_add(payload_bytes) else {
        return false;
    };
    let Ok(hdrop_mem) = (unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes) }) else {
        return false;
    };
    let locked = unsafe { GlobalLock(hdrop_mem) };
    if locked.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hdrop_mem));
        }
        return false;
    }
    unsafe {
        let header = DROPFILES {
            pFiles: header_size as u32,
            pt: POINT::default(),
            fNC: BOOL(0),
            fWide: BOOL(1),
        };
        ptr::write_unaligned(locked.cast::<DROPFILES>(), header);
        ptr::copy_nonoverlapping(
            wide.as_ptr(),
            locked.cast::<u8>().add(header_size).cast::<u16>(),
            wide.len(),
        );
        let _ = GlobalUnlock(hdrop_mem);
    }

    let drop_effect_fmt = preferred_drop_effect_format();
    let effect_mem = if drop_effect_fmt != 0 {
        unsafe { GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<u32>()) }
            .ok()
            .and_then(|mem| {
                let locked_effect = unsafe { GlobalLock(mem) };
                if locked_effect.is_null() {
                    unsafe {
                        let _ = GlobalFree(Some(mem));
                    }
                    return None;
                }
                let effect = if cut {
                    DROPEFFECT_MOVE
                } else {
                    DROPEFFECT_COPY
                };
                unsafe {
                    ptr::write_unaligned(locked_effect.cast::<u32>(), effect);
                    let _ = GlobalUnlock(mem);
                }
                Some(mem)
            })
    } else {
        None
    };

    let Some(_clipboard) = open_clipboard_with_retry() else {
        unsafe {
            let _ = GlobalFree(Some(hdrop_mem));
            if let Some(mem) = effect_mem {
                let _ = GlobalFree(Some(mem));
            }
        }
        return false;
    };
    if unsafe { EmptyClipboard() }.is_err()
        || unsafe { SetClipboardData(CF_HDROP, Some(HANDLE(hdrop_mem.0))) }.is_err()
    {
        unsafe {
            let _ = GlobalFree(Some(hdrop_mem));
            if let Some(mem) = effect_mem {
                let _ = GlobalFree(Some(mem));
            }
        }
        return false;
    }
    if let Some(mem) = effect_mem
        && unsafe { SetClipboardData(drop_effect_fmt, Some(HANDLE(mem.0))) }.is_err()
    {
        unsafe {
            let _ = GlobalFree(Some(mem));
        }
    }
    true
}

pub(crate) fn clipboard_has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP).is_ok() }
}

fn extract_dropped_files(hdrop: HDROP) -> Vec<PathBuf> {
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    if count == 0 {
        return Vec::new();
    }
    let mut files = Vec::with_capacity(count as usize);
    for index in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, index, None) };
        if len == 0 {
            continue;
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let written = unsafe { DragQueryFileW(hdrop, index, Some(&mut buffer)) };
        if written > 0 {
            let path = PathBuf::from(OsString::from_wide(&buffer[..written as usize]));
            if !path.as_os_str().is_empty() {
                files.push(path);
            }
        }
    }
    files
}

pub(crate) fn read_clipboard_files() -> Option<(Vec<PathBuf>, bool)> {
    if !clipboard_has_files() {
        return None;
    }
    let _clipboard = open_clipboard_with_retry()?;
    let handle = unsafe { GetClipboardData(CF_HDROP).ok()? };
    let files = extract_dropped_files(HDROP(handle.0));
    if files.is_empty() {
        return None;
    }
    let mut is_cut = false;
    let drop_effect_fmt = preferred_drop_effect_format();
    if drop_effect_fmt != 0
        && let Ok(effect_handle) = unsafe { GetClipboardData(drop_effect_fmt) }
    {
        let hmem = HGLOBAL(effect_handle.0);
        if unsafe { GlobalSize(hmem) } >= std::mem::size_of::<u32>() {
            let locked = unsafe { GlobalLock(hmem) };
            if !locked.is_null() {
                let effect = unsafe { ptr::read_unaligned(locked.cast::<u32>()) };
                unsafe {
                    let _ = GlobalUnlock(hmem);
                }
                is_cut = (effect & DROPEFFECT_MOVE) != 0;
            }
        }
    }
    Some((files, is_cut))
}

pub(crate) fn choose_wallpaper_async(
    window: &slint::Window,
    english: bool,
    reply: impl FnOnce(std::io::Result<Option<PathBuf>>) + Send + 'static,
) -> std::io::Result<()> {
    let owner = window_hwnd(window).map(|hwnd| hwnd.0 as isize);
    std::thread::Builder::new()
        .name("choose-wallpaper".into())
        .spawn(move || {
            let result = match unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            }
            .ok()
            {
                Ok(()) => {
                    let picked =
                        pick_wallpaper_dialog(owner.map(|raw| HWND(raw as *mut _)), english);
                    unsafe {
                        CoUninitialize();
                    }
                    picked
                }
                Err(error) => Err(std::io::Error::other(error.to_string())),
            };
            reply(result);
        })?;
    Ok(())
}

fn pick_wallpaper_dialog(owner: Option<HWND>, english: bool) -> std::io::Result<Option<PathBuf>> {
    let dialog: IFileOpenDialog = unsafe {
        CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| std::io::Error::other(error.to_string()))?
    };
    let options = unsafe { dialog.GetOptions() }.unwrap_or_default();
    unsafe {
        dialog
            .SetOptions(options | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_DONTADDTORECENT)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
    }
    let filters = [COMDLG_FILTERSPEC {
        pszName: if english {
            w!("Images (JPEG, PNG, WebP)")
        } else {
            w!("ไฟล์ภาพ (JPEG, PNG, WebP)")
        },
        pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp"),
    }];
    unsafe {
        dialog
            .SetFileTypes(&filters)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        dialog
            .SetTitle(if english {
                w!("Choose a wallpaper")
            } else {
                w!("เลือกภาพวอลเปเปอร์")
            })
            .map_err(|error| std::io::Error::other(error.to_string()))?;
    }
    match unsafe { dialog.Show(owner) } {
        Ok(()) => {
            let item = unsafe { dialog.GetResult() }
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            if raw.is_null() {
                return Ok(None);
            }
            let path = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
            unsafe {
                CoTaskMemFree(Some(raw.0.cast()));
            }
            Ok(Some(path))
        }
        Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(None),
        Err(error) => Err(std::io::Error::other(error.to_string())),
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
        let mut dpi_x = 0u32;
        let mut dpi_y = 0u32;
        let scale = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
            && dpi_x > 0
        {
            ((dpi_x * 100 + 48) / 96).max(100) as i32
        } else {
            GetScaleFactorForMonitor(monitor).map_or(100, |factor| factor.0.max(100))
        };
        Some(panel_bounds(
            Rect {
                x: work.left,
                y: work.top,
                width: work.right - work.left,
                height: work.bottom - work.top,
            },
            dimensions,
            scale,
        ))
    }
}

pub(crate) fn present(window: &slint::Window, bounds: Option<Rect>) {
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let tool_style = (style & !(WS_EX_APPWINDOW.0 as isize)) | WS_EX_TOOLWINDOW.0 as isize;
        let mut flags = SWP_NOACTIVATE;
        if tool_style != style {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, tool_style);
            flags |= SWP_FRAMECHANGED;
        }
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

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::{REG_DWORD, REG_SZ};

    #[test]
    fn parse_reg_dword_flag_decodes_zero_and_nonzero_and_rejects_invalid_types() {
        assert_eq!(
            super::parse_reg_dword_flag(REG_DWORD, &0u32.to_le_bytes()),
            Some(false)
        );
        assert_eq!(
            super::parse_reg_dword_flag(REG_DWORD, &1u32.to_le_bytes()),
            Some(true)
        );
        assert_eq!(
            super::parse_reg_dword_flag(REG_DWORD, &42u32.to_le_bytes()),
            Some(true)
        );
        assert_eq!(super::parse_reg_dword_flag(REG_DWORD, &[1, 0]), None);
        assert_eq!(
            super::parse_reg_dword_flag(REG_SZ, &1u32.to_le_bytes()),
            None
        );
    }

    #[test]
    #[ignore = "requires Explorer in the current Windows session"]
    fn locates_explorer_desktop_defview_and_listview() {
        let shell_window = unsafe { super::GetShellWindow() };
        if shell_window.0.is_null() {
            assert!(super::find_desktop_defview_and_listview().is_none());
            return;
        }
        let (defview, listview) = super::find_desktop_defview_and_listview()
            .expect("locate Explorer SHELLDLL_DefView and SysListView32");
        assert!(!defview.0.is_null());
        assert!(!listview.0.is_null());
    }
}
