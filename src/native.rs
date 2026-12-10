use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle as StdOwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS,
    GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WAIT_FAILED,
    WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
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
    COPYDATASTRUCT, CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    SETPROCESSWORKINGSETSIZEEX_FLAGS, SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::Ole::RevokeDragDrop;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateEventW, CreateMutexW, GetCurrentProcess, GetCurrentThreadId, INFINITE,
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, ReleaseCapture, SetActiveWindow, SetFocus,
    UnregisterHotKey,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    DROPFILES, DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, FOLDERID_Desktop,
    FOLDERID_LocalAppData, FOLDERID_PublicDesktop, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FileOpenDialog, GetScaleFactorForMonitor, HDROP, IFileOpenDialog,
    KF_FLAG_DEFAULT, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, RemoveWindowSubclass,
    SHGetKnownFolderPath, SIGDN_FILESYSPATH, SetWindowSubclass, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, GUID, HRESULT, HSTRING, PCWSTR, PWSTR, Result, w};

use crate::{
    hotkey::Hotkey,
    panel_model::{Rect, panel_bounds},
    preferences::Preferences,
};

const HOST_CLASS: PCWSTR = w!("RustSpaceWindowHost");
const PANEL_CTRL_CLASS: PCWSTR = w!("RustSpacePanelCtrl");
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
const WM_PANEL_TOGGLE: u32 = WM_APP + 10;
const WM_PANEL_SHOW: u32 = WM_APP + 11;
const WM_PANEL_SETTINGS: u32 = WM_APP + 12;
const WM_PANEL_REFRESH: u32 = WM_APP + 13;
const WM_PANEL_SYNC_ICONS: u32 = WM_APP + 14;
const WM_PANEL_WALLPAPER_CHANGED: u32 = WM_APP + 15;
const WM_PANEL_QUIT: u32 = WM_APP + 16;
const WM_HOST_PANEL_READY: u32 = WM_APP + 20;
const WM_HOST_PREFS_UPDATED: u32 = WM_APP + 21;
const WM_HOST_PREPARE_UPGRADE: u32 = WM_APP + 22;
const COPYDATA_SET_HOTKEY: usize = 1;
const TRAY_ID: u32 = 1;
const FIRST_HOTKEY_ID: i32 = 1;
const SECOND_HOTKEY_ID: i32 = 2;
const TRAY_RETRY_TIMER: usize = 2;
const TRAY_KEY_SELECT: u32 = NIN_SELECT | 1;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;
const PANEL_SUBCLASS_ID: usize = 0x5253_5043;

#[derive(Clone)]
pub(crate) enum PanelEvent {
    Toggle,
    Show,
    OpenSettings,
    Refresh,
    SyncDesktopIcons(bool),
    WallpaperChanged,
    Deactivated,
    FilesDropped(Vec<PathBuf>),
    Quit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PanelAction {
    Toggle,
    Show,
    OpenSettings,
    Refresh,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TrayCommand {
    Toggle,
    Refresh,
    OpenSettings,
    ToggleDesktopIcons,
    Quit,
}

struct ChildPanel {
    process: Child,
    pid: u32,
    ctrl_hwnd: Option<HWND>,
    spawned_at: Instant,
}

struct HostState {
    hwnd: HWND,
    icon: HICON,
    owns_icon: bool,
    reopen_message: u32,
    taskbar_created: u32,
    tray_v4: bool,
    english: bool,
    hide_desktop_icons: bool,
    hotkey: Option<(i32, Hotkey)>,
    preferences_path: Option<PathBuf>,
    child: Option<ChildPanel>,
    pending_action: Option<PanelAction>,
    upgrading: bool,
}

thread_local! {
    static HOST: RefCell<Option<HostState>> = const { RefCell::new(None) };
    static PANEL_HOOK_HWND: RefCell<Option<HWND>> = const { RefCell::new(None) };
    static PANEL_EVENT_SENDER: RefCell<Option<fn(PanelEvent)>> = const { RefCell::new(None) };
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

pub(crate) fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

fn encode_hotkey_payload(hotkey: Hotkey) -> [u32; 2] {
    [hotkey.modifiers.0, u32::from(hotkey.key)]
}

fn decode_hotkey_payload(payload: [u32; 2]) -> Option<Hotkey> {
    let key = u16::try_from(payload[1]).ok()?;
    if payload[0] == 0 || key == 0 {
        return None;
    }
    Some(Hotkey {
        modifiers: HOT_KEY_MODIFIERS(payload[0]),
        key,
    })
}

pub(crate) struct Instance(HANDLE);

impl Instance {
    pub(crate) fn acquire(reopen_if_running: bool) -> Result<Option<Self>> {
        let mutex = Self(unsafe { CreateMutexW(None, false, INSTANCE_NAME)? });
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Ok(Some(mutex));
        }
        if !reopen_if_running {
            return Ok(None);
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

struct Host {
    hwnd: HWND,
}

impl Host {
    fn create(
        shortcut: Hotkey,
        english: bool,
        hide_desktop_icons: bool,
        preferences_path: Option<PathBuf>,
    ) -> Result<Self> {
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
            let (icon, owns_icon) = match tray_icon() {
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
                    owns_icon,
                    reopen_message: reopen_message(),
                    taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                    tray_v4: false,
                    english,
                    hide_desktop_icons,
                    hotkey,
                    preferences_path,
                    child: None,
                    pending_action: None,
                    upgrading: false,
                });
            });
            install_tray_icon();
            Ok(Self { hwnd })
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
                if state.owns_icon {
                    let _ = DestroyIcon(state.icon);
                }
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

fn replace_hotkey(shortcut: Hotkey) -> bool {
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

fn tray_icon() -> Result<(HICON, bool)> {
    unsafe {
        if let Ok(instance) = GetModuleHandleW(None)
            && let Ok(handle) = LoadImageW(
                Some(instance.into()),
                PCWSTR(ptr::without_provenance::<u16>(1)),
                IMAGE_ICON,
                32,
                32,
                LR_DEFAULTCOLOR,
            )
            && !handle.is_invalid()
        {
            return Ok((HICON(handle.0), true));
        }
        let fallback = LoadIconW(None, IDI_APPLICATION)?;
        Ok((fallback, false))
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
) -> Option<TrayCommand> {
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
            1 => Some(TrayCommand::Toggle),
            2 => Some(TrayCommand::Quit),
            3 => Some(TrayCommand::Refresh),
            4 => Some(TrayCommand::OpenSettings),
            5 => Some(TrayCommand::ToggleDesktopIcons),
            _ => None,
        }
    }
}

fn live_panel_target_in(state: &mut HostState) -> Option<(HWND, u32)> {
    let exited = state
        .child
        .as_mut()
        .is_some_and(|child| matches!(child.process.try_wait(), Ok(Some(_))));
    if exited {
        state.child = None;
        state.pending_action = None;
        return None;
    }
    let child = state.child.as_ref()?;
    let hwnd = child.ctrl_hwnd?;
    if unsafe { IsWindow(Some(hwnd)).as_bool() } {
        Some((hwnd, child.pid))
    } else {
        None
    }
}

fn is_authorized_panel_window(hwnd: HWND, expected_pid: Option<u32>) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return false;
    }
    if let Some(expected) = expected_pid
        && pid != expected
    {
        return false;
    }
    let tracked_pid = HOST.with_borrow(|state| {
        state
            .as_ref()
            .and_then(|s| s.child.as_ref().map(|child| child.pid))
    });
    if tracked_pid == Some(pid) {
        return true;
    }
    process_matches_current_exe(pid)
}

fn panel_action_message(action: PanelAction) -> u32 {
    match action {
        PanelAction::Toggle => WM_PANEL_TOGGLE,
        PanelAction::Show => WM_PANEL_SHOW,
        PanelAction::OpenSettings => WM_PANEL_SETTINGS,
        PanelAction::Refresh => WM_PANEL_REFRESH,
    }
}

fn spawn_panel_child(host_hwnd: HWND, action: PanelAction) {
    let initial = match action {
        PanelAction::OpenSettings => "settings",
        PanelAction::Toggle | PanelAction::Show | PanelAction::Refresh => "show",
    };
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Ok(process) = Command::new(exe)
        .arg("--panel")
        .arg("--host-hwnd")
        .arg((host_hwnd.0 as isize).to_string())
        .arg("--initial-action")
        .arg(initial)
        .spawn()
    else {
        return;
    };
    let pid = process.id();
    unsafe {
        let _ = AllowSetForegroundWindow(pid);
    }
    HOST.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.child = Some(ChildPanel {
                process,
                pid,
                ctrl_hwnd: None,
                spawned_at: Instant::now(),
            });
            state.pending_action = None;
        }
    });
}

fn dispatch_panel_action(action: PanelAction) {
    enum Step {
        Forward(HWND, u32, HWND),
        Spawn(HWND),
        Wait,
    }
    let step = HOST.with_borrow_mut(|state| {
        let Some(state) = state else {
            return Step::Wait;
        };
        if let Some((ctrl_hwnd, pid)) = live_panel_target_in(state) {
            return Step::Forward(ctrl_hwnd, pid, state.hwnd);
        }
        if let Some(child) = state.child.as_ref() {
            match action {
                PanelAction::OpenSettings => {
                    state.pending_action = Some(PanelAction::OpenSettings);
                }
                PanelAction::Toggle if child.spawned_at.elapsed() >= Duration::from_millis(400) => {
                    state.pending_action = Some(PanelAction::Toggle);
                }
                _ => {}
            }
            return Step::Wait;
        }
        if action == PanelAction::Refresh {
            return Step::Wait;
        }
        Step::Spawn(state.hwnd)
    });
    match step {
        Step::Forward(ctrl_hwnd, pid, host_hwnd) => {
            let posted = unsafe {
                if action != PanelAction::Refresh {
                    let _ = AllowSetForegroundWindow(pid);
                }
                PostMessageW(
                    Some(ctrl_hwnd),
                    panel_action_message(action),
                    WPARAM(0),
                    LPARAM(0),
                )
                .is_ok()
            };
            if !posted {
                HOST.with_borrow_mut(|state| {
                    if let Some(state) = state {
                        state.child = None;
                        state.pending_action = None;
                    }
                });
                if action != PanelAction::Refresh {
                    spawn_panel_child(host_hwnd, action);
                }
            }
        }
        Step::Spawn(host_hwnd) => spawn_panel_child(host_hwnd, action),
        Step::Wait => {}
    }
}

fn post_to_live_panel(message: u32, wparam: WPARAM) {
    let target = HOST.with_borrow_mut(|state| state.as_mut().and_then(live_panel_target_in));
    if let Some((ctrl_hwnd, _)) = target {
        unsafe {
            let _ = PostMessageW(Some(ctrl_hwnd), message, wparam, LPARAM(0));
        }
    }
}

fn toggle_host_desktop_icons() {
    let preferences_path =
        HOST.with_borrow(|state| state.as_ref().and_then(|s| s.preferences_path.clone()));
    let mut preferences = Preferences::load(preferences_path.as_deref());
    let next = !preferences.hide_desktop_icons;
    preferences.hide_desktop_icons = next;
    let _ = set_windows_desktop_icons_hidden(next);
    if let Some(path) = preferences_path.as_deref()
        && let Err(error) = preferences.save(path)
    {
        eprintln!("Rust Space preferences: {error}");
    }
    HOST.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.hide_desktop_icons = next;
        }
    });
    post_to_live_panel(WM_PANEL_SYNC_ICONS, WPARAM(usize::from(next)));
}

fn reload_host_preferences() {
    let preferences_path =
        HOST.with_borrow(|state| state.as_ref().and_then(|s| s.preferences_path.clone()));
    let preferences = Preferences::load(preferences_path.as_deref());
    let prev_hide = HOST.with_borrow_mut(|state| {
        let Some(state) = state else {
            return None;
        };
        let previous = state.hide_desktop_icons;
        state.english = preferences.english;
        state.hide_desktop_icons = preferences.hide_desktop_icons;
        Some(previous)
    });
    if prev_hide != Some(preferences.hide_desktop_icons) {
        if preferences.hide_desktop_icons {
            let _ = set_windows_desktop_icons_hidden(true);
        } else {
            restore_windows_desktop_icons_if_hidden_by_app();
        }
    }
}

fn begin_host_shutdown(upgrading: bool) {
    let panel_to_quit = HOST.with_borrow_mut(|state| {
        let Some(state) = state else {
            return None;
        };
        state.upgrading = state.upgrading || upgrading;
        if upgrading {
            unsafe {
                let _ = KillTimer(Some(state.hwnd), TRAY_RETRY_TIMER);
                let _ = Shell_NotifyIconW(NIM_DELETE, &notification(state));
                if let Some((id, _)) = state.hotkey.take() {
                    let _ = UnregisterHotKey(Some(state.hwnd), id);
                }
            }
            None
        } else {
            live_panel_target_in(state).map(|(hwnd, _)| hwnd)
        }
    });
    if let Some(ctrl_hwnd) = panel_to_quit {
        unsafe {
            let _ = PostMessageW(Some(ctrl_hwnd), WM_PANEL_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    unsafe {
        PostQuitMessage(0);
    }
}

fn ghost_child_handle() -> Option<HANDLE> {
    HOST.with_borrow_mut(|state| {
        let state = state.as_mut()?;
        let exited = state
            .child
            .as_mut()
            .is_some_and(|child| matches!(child.process.try_wait(), Ok(Some(_))));
        if exited {
            state.child = None;
            state.pending_action = None;
            return None;
        }
        state
            .child
            .as_ref()
            .map(|child| HANDLE(child.process.as_raw_handle()))
    })
}

fn reap_exited_child() {
    HOST.with_borrow_mut(|state| {
        if let Some(state) = state
            && let Some(child) = state.child.as_mut()
            && !matches!(child.process.try_wait(), Ok(None))
        {
            state.child = None;
            state.pending_action = None;
        }
    });
}

fn pump_pending_messages() -> bool {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
        if msg.message == WM_QUIT {
            return false;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

pub(crate) fn run_ghost_host(initial_show: bool) -> Result<()> {
    let Some(_instance) = Instance::acquire(initial_show)? else {
        return Ok(());
    };
    let preferences_path = Preferences::path();
    let mut preferences = Preferences::load(preferences_path.as_deref());
    let installer_hide_applied =
        if let Some(hide_desktop_icons) = consume_installer_hide_desktop_icons() {
            preferences.hide_desktop_icons = hide_desktop_icons;
            true
        } else {
            false
        };
    let shortcut = Hotkey::parse(&preferences.hotkey).unwrap_or_default();
    preferences.hotkey = shortcut.to_string();
    if installer_hide_applied
        && let Some(path) = preferences_path.as_deref()
        && let Err(error) = preferences.save(path)
    {
        eprintln!("Rust Space preferences: {error}");
    }
    if preferences.hide_desktop_icons {
        let _ = set_windows_desktop_icons_hidden(true);
    } else {
        restore_windows_desktop_icons_if_hidden_by_app();
    }
    let _host = Host::create(
        shortcut,
        preferences.english,
        preferences.hide_desktop_icons,
        preferences_path,
    )?;
    if initial_show {
        dispatch_panel_action(PanelAction::Show);
    }
    trim_working_set();

    loop {
        if let Some(handle) = ghost_child_handle() {
            let wait = unsafe {
                MsgWaitForMultipleObjectsEx(
                    Some(&[handle]),
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if wait == WAIT_OBJECT_0 || wait == WAIT_FAILED {
                reap_exited_child();
                trim_working_set();
                if !pump_pending_messages() {
                    break;
                }
                continue;
            }
            if !pump_pending_messages() {
                break;
            }
        } else {
            let mut msg = MSG::default();
            let status = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if status.0 <= 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    let (child, upgrading) = HOST.with_borrow_mut(|state| {
        state
            .as_mut()
            .map_or((None, false), |s| (s.child.take(), s.upgrading))
    });
    if !upgrading && let Some(mut child) = child {
        unsafe {
            let _ = WaitForSingleObject(HANDLE(child.process.as_raw_handle()), 1500);
        }
        let _ = child.process.try_wait();
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let snapshot = HOST.with_borrow(|state| {
        state.as_ref().map(|s| {
            (
                s.reopen_message,
                s.taskbar_created,
                s.tray_v4,
                s.english,
                s.hide_desktop_icons,
                s.hotkey.map(|(id, _)| id),
            )
        })
    });
    let Some((reopen_message, taskbar_created, tray_v4, english, hide_desktop_icons, hotkey_id)) =
        snapshot
    else {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };

    match message {
        WM_HOTKEY if hotkey_id.is_some_and(|id| wparam.0 == id as usize) => {
            dispatch_panel_action(PanelAction::Toggle);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TRAY_RETRY_TIMER => {
            install_tray_icon();
            LRESULT(0)
        }
        WM_SETTINGCHANGE if wparam.0 == SPI_SETDESKWALLPAPER.0 as usize => {
            post_to_live_panel(WM_PANEL_WALLPAPER_CHANGED, WPARAM(0));
            LRESULT(0)
        }
        WM_CLOSE => {
            begin_host_shutdown(false);
            LRESULT(0)
        }
        WM_ENDSESSION if wparam.0 != 0 => {
            restore_windows_desktop_icons_if_hidden_by_app();
            begin_host_shutdown(false);
            LRESULT(0)
        }
        TRAY_MESSAGE => {
            match ((lparam.0 as u32) & 0xffff, tray_v4) {
                (NIN_SELECT | TRAY_KEY_SELECT, true) | (WM_LBUTTONUP, false) => {
                    dispatch_panel_action(PanelAction::Toggle);
                }
                (WM_CONTEXTMENU, true) | (WM_RBUTTONUP, false) => {
                    if let Some(command) =
                        tray_menu(hwnd, hotkey_id.is_some(), english, hide_desktop_icons)
                    {
                        match command {
                            TrayCommand::Toggle => dispatch_panel_action(PanelAction::Toggle),
                            TrayCommand::Refresh => dispatch_panel_action(PanelAction::Refresh),
                            TrayCommand::OpenSettings => {
                                dispatch_panel_action(PanelAction::OpenSettings)
                            }
                            TrayCommand::ToggleDesktopIcons => toggle_host_desktop_icons(),
                            TrayCommand::Quit => begin_host_shutdown(false),
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_HOST_PANEL_READY => {
            let ctrl_hwnd = HWND(wparam.0 as _);
            let panel_pid = lparam.0 as u32;
            if !is_authorized_panel_window(ctrl_hwnd, Some(panel_pid)) {
                return LRESULT(0);
            }
            unsafe {
                let _ = AllowSetForegroundWindow(panel_pid);
            }
            let (pending, hotkey_available) = HOST.with_borrow_mut(|state| {
                let Some(state) = state else {
                    return (None, false);
                };
                if let Some(child) = state.child.as_mut()
                    && child.pid == panel_pid
                {
                    child.ctrl_hwnd = Some(ctrl_hwnd);
                }
                (state.pending_action.take(), state.hotkey.is_some())
            });
            if let Some(action) = pending {
                unsafe {
                    if action != PanelAction::Refresh {
                        let _ = AllowSetForegroundWindow(panel_pid);
                    }
                    let _ = PostMessageW(
                        Some(ctrl_hwnd),
                        panel_action_message(action),
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            LRESULT(isize::from(hotkey_available))
        }
        WM_COPYDATA => {
            let sender = HWND(wparam.0 as _);
            if lparam.0 == 0 || !is_authorized_panel_window(sender, None) {
                return LRESULT(0);
            }
            let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            if cds.dwData != COPYDATA_SET_HOTKEY
                || cds.cbData as usize != std::mem::size_of::<[u32; 2]>()
                || cds.lpData.is_null()
            {
                return LRESULT(0);
            }
            let payload = unsafe { ptr::read_unaligned(cds.lpData.cast::<[u32; 2]>()) };
            let Some(hotkey) = decode_hotkey_payload(payload) else {
                return LRESULT(0);
            };
            LRESULT(isize::from(replace_hotkey(hotkey)))
        }
        WM_HOST_PREFS_UPDATED => {
            let sender = HWND(wparam.0 as _);
            if is_authorized_panel_window(sender, None) {
                reload_host_preferences();
            }
            LRESULT(0)
        }
        WM_HOST_PREPARE_UPGRADE => {
            let sender = HWND(wparam.0 as _);
            if !is_authorized_panel_window(sender, None) {
                return LRESULT(0);
            }
            restore_windows_desktop_icons_if_hidden_by_app();
            begin_host_shutdown(true);
            LRESULT(1)
        }
        _ if reopen_message != 0 && reopen_message == message => {
            dispatch_panel_action(PanelAction::Show);
            LRESULT(0)
        }
        _ if taskbar_created != 0 && taskbar_created == message => {
            install_tray_icon();
            if hide_desktop_icons {
                let _ = set_windows_desktop_icons_hidden(true);
            }
            post_to_live_panel(WM_PANEL_REFRESH, WPARAM(0));
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub(crate) struct PanelIpc {
    hwnd: HWND,
}

impl PanelIpc {
    pub(crate) fn create(send: fn(PanelEvent)) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(panel_ctrl_proc),
                hInstance: instance,
                lpszClassName: PANEL_CTRL_CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_thread());
            }
            PANEL_EVENT_SENDER.with_borrow_mut(|slot| *slot = Some(send));
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PANEL_CTRL_CLASS,
                w!("Rust Space panel ipc"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    PANEL_EVENT_SENDER.with_borrow_mut(|slot| *slot = None);
                    let _ = UnregisterClassW(PANEL_CTRL_CLASS, Some(instance));
                    return Err(error);
                }
            };
            Ok(Self { hwnd })
        }
    }

    pub(crate) fn notify_ready(&self, host_hwnd: isize) -> bool {
        if !Self::is_host_alive(host_hwnd) {
            return true;
        }
        let mut result = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                HWND(host_hwnd as _),
                WM_HOST_PANEL_READY,
                WPARAM(self.hwnd.0 as usize),
                LPARAM(std::process::id() as isize),
                SMTO_ABORTIFHUNG,
                1500,
                Some(&mut result),
            )
            .0 != 0
        };
        if ok { result != 0 } else { true }
    }

    pub(crate) fn request_hotkey_change(&self, host_hwnd: isize, hotkey: Hotkey) -> bool {
        if !Self::is_host_alive(host_hwnd) {
            return false;
        }
        let payload = encode_hotkey_payload(hotkey);
        let cds = COPYDATASTRUCT {
            dwData: COPYDATA_SET_HOTKEY,
            cbData: std::mem::size_of::<[u32; 2]>() as u32,
            lpData: payload.as_ptr() as *mut _,
        };
        let mut result = 0usize;
        let sent = unsafe {
            SendMessageTimeoutW(
                HWND(host_hwnd as _),
                WM_COPYDATA,
                WPARAM(self.hwnd.0 as usize),
                LPARAM(&cds as *const COPYDATASTRUCT as isize),
                SMTO_ABORTIFHUNG,
                1000,
                Some(&mut result),
            )
            .0 != 0
        };
        sent && result != 0
    }

    pub(crate) fn notify_prefs_updated(&self, host_hwnd: isize) {
        if !Self::is_host_alive(host_hwnd) {
            return;
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(host_hwnd as _)),
                WM_HOST_PREFS_UPDATED,
                WPARAM(self.hwnd.0 as usize),
                LPARAM(0),
            );
        }
    }

    pub(crate) fn prepare_upgrade(&self, host_hwnd: isize) -> bool {
        if !Self::is_host_alive(host_hwnd) {
            return false;
        }
        let mut result = 0usize;
        let sent = unsafe {
            SendMessageTimeoutW(
                HWND(host_hwnd as _),
                WM_HOST_PREPARE_UPGRADE,
                WPARAM(self.hwnd.0 as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                2000,
                Some(&mut result),
            )
            .0 != 0
        };
        sent && result != 0
    }

    pub(crate) fn is_host_alive(host_hwnd: isize) -> bool {
        host_hwnd != 0 && unsafe { IsWindow(Some(HWND(host_hwnd as _))).as_bool() }
    }
}

impl Drop for PanelIpc {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            if let Ok(instance) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(PANEL_CTRL_CLASS, Some(instance.into()));
            }
        }
        PANEL_EVENT_SENDER.with_borrow_mut(|slot| *slot = None);
    }
}

unsafe extern "system" fn panel_ctrl_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let event = match message {
        WM_PANEL_TOGGLE => Some(PanelEvent::Toggle),
        WM_PANEL_SHOW => Some(PanelEvent::Show),
        WM_PANEL_SETTINGS => Some(PanelEvent::OpenSettings),
        WM_PANEL_REFRESH => Some(PanelEvent::Refresh),
        WM_PANEL_SYNC_ICONS => Some(PanelEvent::SyncDesktopIcons(wparam.0 != 0)),
        WM_PANEL_WALLPAPER_CHANGED => Some(PanelEvent::WallpaperChanged),
        WM_PANEL_QUIT => Some(PanelEvent::Quit),
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    };
    if let Some(event) = event
        && let Some(send) = PANEL_EVENT_SENDER.with_borrow(|slot| *slot)
    {
        send(event);
    }
    LRESULT(0)
}

unsafe extern "system" fn panel_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    _ref_data: usize,
) -> LRESULT {
    if message == WM_DROPFILES {
        let hdrop = HDROP(wparam.0 as _);
        let paths = extract_dropped_files(hdrop);
        unsafe {
            DragFinish(hdrop);
        }
        if !paths.is_empty()
            && let Some(send) = PANEL_EVENT_SENDER.with_borrow(|slot| *slot)
        {
            send(PanelEvent::FilesDropped(paths));
        }
        return LRESULT(0);
    }
    let deactivated = (message == WM_ACTIVATE && (wparam.0 & 0xffff) == WA_INACTIVE as usize)
        || (message == WM_ACTIVATEAPP && wparam.0 == 0);
    if deactivated && let Some(send) = PANEL_EVENT_SENDER.with_borrow(|slot| *slot) {
        send(PanelEvent::Deactivated);
    }
    if message == WM_NCDESTROY {
        PANEL_HOOK_HWND.with_borrow_mut(|slot| {
            if *slot == Some(hwnd) {
                *slot = None;
            }
        });
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(panel_subclass_proc), subclass_id);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn window_hwnd(window: &slint::Window) -> Option<HWND> {
    let provider = window.window_handle();
    let raw = provider.window_handle().ok()?;
    match raw.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

fn attach_panel_hooks_hwnd(hwnd: HWND, send: fn(PanelEvent)) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    PANEL_EVENT_SENDER.with_borrow_mut(|slot| *slot = Some(send));
    PANEL_HOOK_HWND.with_borrow_mut(|slot| {
        if *slot == Some(hwnd) {
            return true;
        }
        if let Some(previous) = *slot
            && unsafe { IsWindow(Some(previous)).as_bool() }
        {
            unsafe {
                let _ =
                    RemoveWindowSubclass(previous, Some(panel_subclass_proc), PANEL_SUBCLASS_ID);
            }
        }
        let attached = unsafe {
            SetWindowSubclass(hwnd, Some(panel_subclass_proc), PANEL_SUBCLASS_ID, 0).as_bool()
        };
        if attached {
            *slot = Some(hwnd);
            unsafe {
                // Revoke winit's default OLE drop target so Explorer delivers WM_DROPFILES directly.
                let _ = RevokeDragDrop(hwnd);
                DragAcceptFiles(hwnd, true);
            }
        }
        attached
    })
}

pub(crate) fn attach_panel_hooks(window: &slint::Window, send: fn(PanelEvent)) -> bool {
    let Some(hwnd) = window_hwnd(window) else {
        return false;
    };
    attach_panel_hooks_hwnd(hwnd, send)
}

pub(crate) fn is_window_foreground(window: &slint::Window) -> bool {
    let Some(hwnd) = window_hwnd(window) else {
        return false;
    };
    unsafe { GetForegroundWindow() == hwnd }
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

fn activate_window(hwnd: HWND) -> bool {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() == hwnd {
            let _ = SetActiveWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            return true;
        }
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if fg.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, None)
        };
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetActiveWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
        GetForegroundWindow() == hwnd
    }
}

fn present_hwnd(hwnd: HWND, bounds: Option<Rect>) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let tool_style = (style & !((WS_EX_APPWINDOW.0 | WS_EX_NOACTIVATE.0) as isize))
            | WS_EX_TOOLWINDOW.0 as isize;
        let mut flags = SET_WINDOW_POS_FLAGS(0);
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
        activate_window(hwnd)
    }
}

pub(crate) fn present(window: &slint::Window, bounds: Option<Rect>) -> bool {
    let Some(hwnd) = window_hwnd(window) else {
        return false;
    };
    present_hwnd(hwnd, bounds)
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
    use std::cell::Cell;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Registry::{REG_DWORD, REG_SZ};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetForegroundWindow,
        GetShellWindow, GetWindowLongPtrW, RegisterClassW, SW_SHOW, SendMessageW, ShowWindow,
        UnregisterClassW, WA_ACTIVE, WA_INACTIVE, WM_ACTIVATE, WM_ACTIVATEAPP, WNDCLASSW,
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    use windows::core::w;

    use super::{PanelEvent, attach_panel_hooks_hwnd, present_hwnd};

    thread_local! {
        static TEST_DEACTIVATED: Cell<usize> = const { Cell::new(0) };
    }

    unsafe extern "system" fn test_wnd_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    fn record_test_event(event: PanelEvent) {
        if matches!(event, PanelEvent::Deactivated) {
            TEST_DEACTIVATED.with(|count| count.set(count.get() + 1));
        }
    }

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
    fn hotkey_ipc_payload_round_trips_and_rejects_invalid_values() {
        let default = crate::hotkey::Hotkey::default();
        let encoded = super::encode_hotkey_payload(default);
        assert_eq!(super::decode_hotkey_payload(encoded), Some(default));
        assert_eq!(super::decode_hotkey_payload([0, 0x20]), None);
        assert_eq!(super::decode_hotkey_payload([1, 0]), None);
        assert_eq!(
            super::decode_hotkey_payload([1, u32::from(u16::MAX) + 1]),
            None
        );
    }

    #[test]
    fn panel_ipc_is_host_alive_rejects_null_handle() {
        assert!(!super::PanelIpc::is_host_alive(0));
    }

    #[test]
    fn attach_panel_hooks_rejects_null_hwnd() {
        assert!(!attach_panel_hooks_hwnd(HWND::default(), record_test_event));
    }

    #[test]
    fn panel_subclass_reports_wm_activate_and_wm_activateapp_deactivation_and_reattaches() {
        let class_name = w!("RustSpaceBlurHookUnitTest");
        unsafe {
            let instance = GetModuleHandleW(None).unwrap().into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: instance,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&class);

            let hwnd1 = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name,
                w!("Test 1"),
                WS_POPUP,
                -32000,
                -32000,
                64,
                64,
                None,
                None,
                Some(instance),
                None,
            )
            .expect("create first test window");

            TEST_DEACTIVATED.with(|count| count.set(0));
            assert!(attach_panel_hooks_hwnd(hwnd1, record_test_event));
            // Idempotent re-attach on same HWND succeeds without double-hooking.
            assert!(attach_panel_hooks_hwnd(hwnd1, record_test_event));

            let _ = SendMessageW(hwnd1, WM_ACTIVATE, Some(WPARAM(WA_ACTIVE as usize)), None);
            let _ = SendMessageW(hwnd1, WM_ACTIVATEAPP, Some(WPARAM(1)), None);
            assert_eq!(TEST_DEACTIVATED.with(Cell::get), 0);

            let _ = SendMessageW(hwnd1, WM_ACTIVATE, Some(WPARAM(WA_INACTIVE as usize)), None);
            assert_eq!(TEST_DEACTIVATED.with(Cell::get), 1);

            let _ = SendMessageW(hwnd1, WM_ACTIVATEAPP, Some(WPARAM(0)), None);
            assert_eq!(TEST_DEACTIVATED.with(Cell::get), 2);

            let _ = DestroyWindow(hwnd1);

            // After WM_NCDESTROY, attaching to a new HWND must succeed cleanly.
            let hwnd2 = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name,
                w!("Test 2"),
                WS_POPUP,
                -32000,
                -32000,
                64,
                64,
                None,
                None,
                Some(instance),
                None,
            )
            .expect("create second test window");

            assert!(attach_panel_hooks_hwnd(hwnd2, record_test_event));
            let _ = SendMessageW(hwnd2, WM_ACTIVATE, Some(WPARAM(WA_INACTIVE as usize)), None);
            assert_eq!(TEST_DEACTIVATED.with(Cell::get), 3);

            let _ = DestroyWindow(hwnd2);
            let _ = UnregisterClassW(class_name, Some(instance));
        }
    }

    #[test]
    #[ignore = "requires interactive desktop session to test foreground activation"]
    fn present_activates_panel_and_clicking_another_window_fires_deactivated() {
        let class_name = w!("RustSpaceBlurLiveActivationTest");
        unsafe {
            let instance = GetModuleHandleW(None).unwrap().into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: instance,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&class);

            let panel_hwnd = CreateWindowExW(
                WS_EX_APPWINDOW | WS_EX_NOACTIVATE,
                class_name,
                w!("Panel Test"),
                WS_POPUP,
                100,
                100,
                120,
                120,
                None,
                None,
                Some(instance),
                None,
            )
            .expect("create panel test window");
            let other_hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name,
                w!("Other Test"),
                WS_POPUP,
                260,
                100,
                120,
                120,
                None,
                None,
                Some(instance),
                None,
            )
            .expect("create other test window");

            let _ = ShowWindow(panel_hwnd, SW_SHOW);
            let _ = ShowWindow(other_hwnd, SW_SHOW);

            TEST_DEACTIVATED.with(|count| count.set(0));
            assert!(attach_panel_hooks_hwnd(panel_hwnd, record_test_event));
            let activated = present_hwnd(panel_hwnd, None);
            let ex_style = GetWindowLongPtrW(panel_hwnd, GWL_EXSTYLE);
            assert_ne!(ex_style & (WS_EX_TOOLWINDOW.0 as isize), 0);
            assert_ne!(ex_style & (WS_EX_TOPMOST.0 as isize), 0);
            assert_eq!(ex_style & (WS_EX_APPWINDOW.0 as isize), 0);
            assert_eq!(ex_style & (WS_EX_NOACTIVATE.0 as isize), 0);
            assert_eq!(
                GetActiveWindow(),
                panel_hwnd,
                "expected panel_hwnd to become the active window"
            );
            if !GetShellWindow().0.is_null() {
                assert!(
                    activated && GetForegroundWindow() == panel_hwnd,
                    "expected panel_hwnd to become foreground window in interactive session"
                );
            }

            // Activating another window must trigger real WM_ACTIVATE(WA_INACTIVE) on panel_hwnd.
            TEST_DEACTIVATED.with(|count| count.set(0));
            let _ = super::activate_window(other_hwnd);
            assert_eq!(GetActiveWindow(), other_hwnd);
            assert!(
                TEST_DEACTIVATED.with(Cell::get) >= 1,
                "expected Deactivated event when focus moved to another window"
            );

            let _ = DestroyWindow(other_hwnd);
            let _ = DestroyWindow(panel_hwnd);
            let _ = UnregisterClassW(class_name, Some(instance));
        }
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
