use std::cell::RefCell;
use std::collections::VecDeque;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::FileTypeExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::time::UNIX_EPOCH;

use image::{DynamicImage, GenericImageView, ImageDecoder, ImageReader, Limits};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_FAIL, E_NOINTERFACE,
    E_OUTOFMEMORY, E_POINTER, E_UNEXPECTED, ERROR_CANCELLED, HANDLE, HWND, LPARAM, LRESULT, POINT,
    S_OK, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC,
};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree, IDataObject, IServiceProvider,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, DoDragDrop,
    IDropSource, IDropSource_Vtbl, OleInitialize, OleUninitialize,
};
use windows::Win32::System::SystemServices::{
    MK_LBUTTON, MODIFIERKEYS_FLAGS, SFGAO_FOLDER, SFGAO_STREAM,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_PTINVOKE,
    CMINVOKECOMMANDINFOEX, CSIDL_DESKTOP, FO_COPY, FO_DELETE, FO_MOVE, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_RENAMEONCOLLISION, FOF_WANTNUKEWARNING, IContextMenu, IContextMenu2,
    IContextMenu3, IEnumIDList, IFolderView, ILCombine, IPersistFolder2, IShellBrowser,
    IShellFolder, IShellItem, IShellItemImageFactory, IShellWindows, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_INVOKEIDLIST, SEE_MASK_UNICODE, SHBindToParent, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS,
    SHCreateDataObject, SHCreateItemFromIDList, SHCreateShellItemArrayFromIDLists,
    SHELLEXECUTEINFOW, SHEmptyRecycleBinW, SHFILEOPSTRUCTW, SHFileOperationW, SHGetDesktopFolder,
    SHGetNameFromIDList, SHOpenFolderAndSelectItems, SID_STopLevelBrowser, SIGDN,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK,
    SIIGBF_CROPTOSQUARE, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY, SVGIO_ALLVIEW, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellExecuteExW, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetCursorPos, HMENU, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, PostMessageW, QS_ALLINPUT, RegisterClassW, SW_SHOWNORMAL, SetForegroundWindow,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage, UnregisterClassW,
    WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_NULL, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{
    BOOL, Error, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCSTR, PCWSTR, Result, w,
};

use crate::catalog::FileMeta;
use crate::icon_treatment::{
    normalize_premultiplied_alpha, reduce_white_plate_rgba, remove_invalid_shell_border,
};

const MAX_THUMBNAIL_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_THUMBNAIL_DIM: u32 = 16_384;
const MAX_THUMBNAIL_PIXELS: u64 = 33_554_432;
const MAX_THUMBNAIL_DECODE_ALLOC: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct IconRequest {
    pub(crate) index: usize,
    pub(crate) edge: i32,
    pub(crate) reduce_plate: bool,
    pub(crate) thumbnail: bool,
}

pub(crate) enum Command {
    Refresh(u64),
    LoadIcons {
        generation: u64,
        items: Vec<IconRequest>,
    },
    PauseIcons,
    Shutdown,
    Open {
        generation: u64,
        index: usize,
        request: u64,
    },
    OpenVerb {
        generation: u64,
        index: usize,
        verb: String,
        request: u64,
    },
    Reveal {
        generation: u64,
        index: usize,
        request: u64,
    },
    DeleteItems {
        generation: u64,
        indices: Vec<usize>,
        permanent: bool,
        request: u64,
    },
    RenameItem {
        generation: u64,
        index: usize,
        new_name: String,
        request: u64,
    },
    PasteFiles {
        sources: Vec<PathBuf>,
        cut: bool,
        request: u64,
    },
    CreateItem {
        name: String,
        is_folder: bool,
        request: u64,
    },
    EmptyRecycleBin {
        request: u64,
    },
    ShowNativeContextMenu {
        generation: u64,
        index: usize,
        extended: bool,
        request: u64,
    },
    StartDrag {
        generation: u64,
        indices: Vec<usize>,
        request: u64,
    },
}

pub(crate) enum Event {
    Snapshot {
        generation: u64,
        result: std::result::Result<Vec<FileMeta>, String>,
    },
    Icon {
        generation: u64,
        index: usize,
        edge: i32,
        thumbnail: bool,
        icon: IconPixels,
    },
    Opened {
        request: u64,
        result: std::result::Result<(), String>,
    },
    Mutated {
        request: u64,
        result: std::result::Result<(), String>,
    },
    NativeMenuFinished {
        request: u64,
        invoked: bool,
        result: std::result::Result<(), String>,
    },
    DragFinished {
        request: u64,
        moved: bool,
    },
}

pub(crate) struct IconPixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
    pub(crate) reduced_rgba: Option<Vec<u8>>,
    pub(crate) border_removed: bool,
}

pub(crate) struct ShellSender {
    sender: Sender<Command>,
    wake: Arc<OwnedHandle>,
}

impl ShellSender {
    pub(crate) fn send(
        &self,
        command: Command,
    ) -> std::result::Result<(), mpsc::SendError<Command>> {
        self.sender.send(command)?;
        let _ = unsafe { SetEvent(HANDLE(self.wake.as_raw_handle())) };
        Ok(())
    }
}

impl Drop for ShellSender {
    fn drop(&mut self) {
        let _ = self.send(Command::Shutdown);
    }
}

pub(crate) fn start(send_event: impl Fn(Event) + Send + 'static) -> std::io::Result<ShellSender> {
    let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let wake = Arc::new(unsafe { OwnedHandle::from_raw_handle(event.0) });
    let worker_event = wake.clone();
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("rust-space-shell".into())
        .spawn(move || {
            let apartment = Apartment::initialize();
            let mut generation = 0;
            let mut ids: Vec<WorkerItem> = Vec::new();
            let mut pending: VecDeque<IconRequest> = VecDeque::new();
            let mut icon_dc: Option<MemoryDc> = None;
            loop {
                pump_messages();
                match receiver.try_recv() {
                    Ok(Command::Refresh(revision)) => {
                        generation = revision;
                        ids.clear();
                        pending.clear();
                        let result = match &apartment {
                            Ok(_) => read_desktop(),
                            Err(error) => Err(error.clone()),
                        }
                        .map(|entries| {
                            let (new_ids, data) = entries
                                .into_iter()
                                .map(|entry| {
                                    let item = WorkerItem {
                                        id: entry.id,
                                        path: entry.meta.path.clone(),
                                    };
                                    (item, entry.meta)
                                })
                                .unzip();
                            ids = new_ids;
                            data
                        })
                        .map_err(|error| error.to_string());
                        send_event(Event::Snapshot { generation, result });
                    }
                    Ok(Command::LoadIcons {
                        generation: revision,
                        items,
                    }) if revision == generation => {
                        // Latest-viewport priority: replace stale off-screen icon requests.
                        pending.clear();
                        for item in items {
                            if !pending.contains(&item) {
                                pending.push_back(item);
                            }
                        }
                    }
                    Ok(Command::PauseIcons) => pending.clear(),
                    Ok(Command::LoadIcons { .. }) => {}
                    Ok(Command::Open {
                        generation: revision,
                        index,
                        request,
                    }) => {
                        let result = current_entry(&ids, generation, revision, index)
                            .ok_or_else(|| "Desktop changed".to_owned())
                            .and_then(|item| {
                                open_entry(&item.id, None).map_err(|error| error.to_string())
                            });
                        send_event(Event::Opened { request, result });
                    }
                    Ok(Command::OpenVerb {
                        generation: revision,
                        index,
                        verb,
                        request,
                    }) => {
                        let result = current_entry(&ids, generation, revision, index)
                            .ok_or_else(|| "Desktop changed".to_owned())
                            .and_then(|item| {
                                open_entry(&item.id, Some(&verb)).map_err(|error| error.to_string())
                            });
                        send_event(Event::Opened { request, result });
                    }
                    Ok(Command::Reveal {
                        generation: revision,
                        index,
                        request,
                    }) => {
                        let result = current_entry(&ids, generation, revision, index)
                            .ok_or_else(|| "Desktop changed".to_owned())
                            .and_then(|item| {
                                reveal_entry(&item.id).map_err(|error| error.to_string())
                            });
                        send_event(Event::Opened { request, result });
                    }
                    Ok(Command::DeleteItems {
                        generation: revision,
                        indices,
                        permanent,
                        request,
                    }) => {
                        let result = delete_items(&ids, generation, revision, &indices, permanent);
                        send_event(Event::Mutated { request, result });
                    }
                    Ok(Command::RenameItem {
                        generation: revision,
                        index,
                        new_name,
                        request,
                    }) => {
                        let result = current_entry(&ids, generation, revision, index)
                            .ok_or_else(|| "Desktop changed".to_owned())
                            .and_then(|item| rename_worker_item(item, &new_name));
                        send_event(Event::Mutated { request, result });
                    }
                    Ok(Command::PasteFiles {
                        sources,
                        cut,
                        request,
                    }) => {
                        let result = paste_files(&sources, cut);
                        send_event(Event::Mutated { request, result });
                    }
                    Ok(Command::CreateItem {
                        name,
                        is_folder,
                        request,
                    }) => {
                        let result = crate::native::user_desktop_dir()
                            .ok_or_else(|| "Desktop folder unavailable".to_owned())
                            .and_then(|dir| create_item_in_dir(&dir, &name, is_folder).map(|_| ()));
                        send_event(Event::Mutated { request, result });
                    }
                    Ok(Command::EmptyRecycleBin { request }) => {
                        let result = empty_recycle_bin();
                        send_event(Event::Mutated { request, result });
                    }
                    Ok(Command::ShowNativeContextMenu {
                        generation: revision,
                        index,
                        extended,
                        request,
                    }) => {
                        let (invoked, result) =
                            match current_entry(&ids, generation, revision, index) {
                                Some(item) => match show_native_context_menu(&item.id, extended) {
                                    Ok(invoked) => (invoked, Ok(())),
                                    Err(error) => (false, Err(error.to_string())),
                                },
                                None => (false, Err("Desktop changed".to_owned())),
                            };
                        send_event(Event::NativeMenuFinished {
                            request,
                            invoked,
                            result,
                        });
                    }
                    Ok(Command::StartDrag {
                        generation: revision,
                        indices,
                        request,
                    }) => {
                        let moved = start_drag(&ids, generation, revision, &indices);
                        send_event(Event::DragFinished { request, moved });
                    }
                    Ok(Command::Shutdown) | Err(TryRecvError::Disconnected) => break,
                    Err(TryRecvError::Empty) => {
                        if let Some(request) = pending.pop_front() {
                            let icon = ids.get(request.index).and_then(|item| {
                                if request.thumbnail {
                                    read_thumbnail(
                                        &item.id,
                                        item.path.as_deref(),
                                        request.edge,
                                        &mut icon_dc,
                                    )
                                } else {
                                    read_icon(
                                        &item.id,
                                        request.edge,
                                        request.reduce_plate,
                                        &mut icon_dc,
                                    )
                                }
                            });
                            if let Some(icon) = icon {
                                send_event(Event::Icon {
                                    generation,
                                    index: request.index,
                                    edge: request.edge,
                                    thumbnail: request.thumbnail,
                                    icon,
                                });
                            }
                            continue;
                        }
                        unsafe {
                            MsgWaitForMultipleObjectsEx(
                                Some(&[HANDLE(worker_event.as_raw_handle())]),
                                u32::MAX,
                                QS_ALLINPUT,
                                MWMO_INPUTAVAILABLE,
                            );
                        }
                    }
                }
            }
        })?;
    Ok(ShellSender { sender, wake })
}

fn current_entry<T>(entries: &[T], generation: u64, expected: u64, index: usize) -> Option<&T> {
    (generation == expected)
        .then(|| entries.get(index))
        .flatten()
}

struct Apartment;

impl Apartment {
    fn initialize() -> Result<Self> {
        unsafe {
            OleInitialize(None)?;
        }
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

#[repr(C)]
struct StaticDropSource {
    vtable: *const IDropSource_Vtbl,
}

// SAFETY: The static COM object has no mutable state; all vtable methods are stateless.
unsafe impl Sync for StaticDropSource {}

static DROP_SOURCE_VTBL: IDropSource_Vtbl = IDropSource_Vtbl {
    base__: IUnknown_Vtbl {
        QueryInterface: drop_source_query_interface,
        AddRef: drop_source_add_ref,
        Release: drop_source_release,
    },
    QueryContinueDrag: drop_source_query_continue,
    GiveFeedback: drop_source_give_feedback,
};

static STATIC_DROP_SOURCE: StaticDropSource = StaticDropSource {
    vtable: &DROP_SOURCE_VTBL,
};

unsafe extern "system" fn drop_source_query_interface(
    this: *mut std::ffi::c_void,
    riid: *const GUID,
    ppv: *mut *mut std::ffi::c_void,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    if !riid.is_null() && unsafe { *riid == IUnknown::IID || *riid == IDropSource::IID } {
        unsafe { *ppv = this };
        S_OK
    } else {
        unsafe { *ppv = std::ptr::null_mut() };
        E_NOINTERFACE
    }
}

unsafe extern "system" fn drop_source_add_ref(_this: *mut std::ffi::c_void) -> u32 {
    1
}

unsafe extern "system" fn drop_source_release(_this: *mut std::ffi::c_void) -> u32 {
    1
}

unsafe extern "system" fn drop_source_query_continue(
    _this: *mut std::ffi::c_void,
    escape_pressed: BOOL,
    key_state: MODIFIERKEYS_FLAGS,
) -> HRESULT {
    if escape_pressed.as_bool() {
        DRAGDROP_S_CANCEL
    } else if (key_state.0 & MK_LBUTTON.0) == 0 {
        DRAGDROP_S_DROP
    } else {
        S_OK
    }
}

unsafe extern "system" fn drop_source_give_feedback(
    _this: *mut std::ffi::c_void,
    _effect: DROPEFFECT,
) -> HRESULT {
    DRAGDROP_S_USEDEFAULTCURSORS
}

fn static_drop_source() -> IDropSource {
    // SAFETY: `STATIC_DROP_SOURCE` lives for `'static`, starts with a valid `IDropSource_Vtbl`,
    // and uses no-op AddRef/Release so dropping the `IDropSource` wrapper is always valid.
    unsafe { IDropSource::from_raw(&STATIC_DROP_SOURCE as *const StaticDropSource as *mut _) }
}

fn pump_messages() {
    let mut message = MSG::default();
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

struct Pidl(NonNull<ITEMIDLIST>);

impl Pidl {
    fn new(pointer: *mut ITEMIDLIST) -> Result<Self> {
        NonNull::new(pointer)
            .map(Self)
            .ok_or_else(|| Error::from_hresult(E_OUTOFMEMORY))
    }

    fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0.as_ptr()
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.as_ptr().cast())) };
    }
}

struct WorkerItem {
    id: Pidl,
    path: Option<String>,
}

struct Entry {
    meta: FileMeta,
    id: Pidl,
}

fn read_desktop() -> Result<Vec<Entry>> {
    match read_desktop_from_explorer() {
        Ok(entries) if !entries.is_empty() => Ok(entries),
        Ok(empty) => match read_desktop_from_shell_folder() {
            Ok(fallback) if !fallback.is_empty() => Ok(fallback),
            _ => Ok(empty),
        },
        Err(_) => read_desktop_from_shell_folder(),
    }
}

fn read_desktop_from_explorer() -> Result<Vec<Entry>> {
    // Ask Explorer for its actual Desktop view, which includes shared and virtual items.
    unsafe {
        let shell_windows: IShellWindows =
            CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let mut explorer_hwnd = 0;
        let desktop = shell_windows.FindWindowSW(
            &VARIANT::from(CSIDL_DESKTOP as i32),
            &VARIANT::default(),
            SWC_DESKTOP,
            &mut explorer_hwnd,
            SWFO_NEEDDISPATCH,
        )?;
        let services: IServiceProvider = desktop.cast()?;
        let browser: IShellBrowser = services.QueryService(&SID_STopLevelBrowser)?;
        let view: IFolderView = browser.QueryActiveShellView()?.cast()?;
        let parent = Pidl::new(view.GetFolder::<IPersistFolder2>()?.GetCurFolder()?)?;
        // ItemCount reports an empty Desktop without relying on an empty Shell enumerator.
        if view.ItemCount(SVGIO_ALLVIEW)? == 0 {
            return Ok(Vec::new());
        }
        let enumerator: IEnumIDList = view.Items(SVGIO_ALLVIEW)?;
        collect_entries(Some(&parent), &enumerator)
    }
}

fn read_desktop_from_shell_folder() -> Result<Vec<Entry>> {
    unsafe {
        let desktop: IShellFolder = SHGetDesktopFolder()?;
        let parent = desktop
            .cast::<IPersistFolder2>()
            .ok()
            .and_then(|folder| folder.GetCurFolder().ok())
            .and_then(|raw| Pidl::new(raw).ok());
        let mut enumerator = None;
        desktop
            .EnumObjects(
                HWND::default(),
                (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32,
                &mut enumerator,
            )
            .ok()?;
        let Some(enumerator) = enumerator else {
            return Ok(Vec::new());
        };
        collect_entries(parent.as_ref(), &enumerator)
    }
}

unsafe fn collect_entries(parent: Option<&Pidl>, enumerator: &IEnumIDList) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    loop {
        let mut batch = [std::ptr::null_mut(); 64];
        let mut count = 0;
        unsafe { enumerator.Next(&mut batch, Some(&mut count)) }.ok()?;
        if count == 0 {
            break;
        }
        let fetched = (count as usize).min(batch.len());
        for raw in batch.into_iter().take(fetched) {
            let Ok(relative) = Pidl::new(raw) else {
                continue;
            };
            let id = match parent {
                Some(parent) => {
                    let combined =
                        unsafe { ILCombine(Some(parent.as_ptr()), Some(relative.as_ptr())) };
                    let Ok(id) = Pidl::new(combined) else {
                        continue;
                    };
                    id
                }
                None => relative,
            };
            let Ok(display_name) = shell_name(&id, SIGDN_NORMALDISPLAY) else {
                continue;
            };
            let path = shell_name(&id, SIGDN_FILESYSPATH).ok();
            let identity = path
                .clone()
                .or_else(|| shell_name(&id, SIGDN_DESKTOPABSOLUTEPARSING).ok());
            let (folder, modified, size_bytes) = if let Some(path_str) = path.as_deref() {
                if let Some(meta) = filesystem_meta(path_str) {
                    meta
                } else {
                    let is_folder = unsafe {
                        SHCreateItemFromIDList::<IShellItem>(id.as_ptr())
                            .and_then(|item| item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM))
                    }
                    .is_ok_and(|attributes| {
                        attributes.contains(SFGAO_FOLDER) && !attributes.contains(SFGAO_STREAM)
                    });
                    (is_folder, 0, 0)
                }
            } else {
                (false, 0, 0)
            };
            entries.push(Entry {
                meta: FileMeta::new(
                    display_name,
                    identity,
                    path.as_deref(),
                    folder,
                    modified,
                    size_bytes,
                ),
                id,
            });
        }
    }
    Ok(entries)
}

fn filesystem_meta(path: &str) -> Option<(bool, u64, u64)> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    let kind = metadata.file_type();
    let is_dir = kind.is_dir() || kind.is_symlink_dir();
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_secs());
    let size_bytes = if is_dir { 0 } else { metadata.len() };
    Some((is_dir, modified, size_bytes))
}

fn shell_name(id: &Pidl, format: SIGDN) -> Result<String> {
    unsafe {
        let value = SHGetNameFromIDList(id.as_ptr(), format)?;
        if value.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let display = String::from_utf16_lossy(value.as_wide());
        CoTaskMemFree(Some(value.0.cast()));
        Ok(display)
    }
}

fn open_entry(id: &Pidl, verb: Option<&str>) -> Result<()> {
    let wide_verb: Option<Vec<u16>> = verb
        .filter(|value| !value.is_empty())
        .map(|value| value.encode_utf16().chain(std::iter::once(0)).collect());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
        lpVerb: wide_verb
            .as_ref()
            .map_or(PCWSTR::null(), |buffer| PCWSTR(buffer.as_ptr())),
        lpIDList: id.0.as_ptr().cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // ShellExecute takes the existing item ID and uses its default or requested verb asynchronously.
    unsafe { ShellExecuteExW(&mut info) }
}

fn reveal_entry(id: &Pidl) -> Result<()> {
    unsafe { SHOpenFolderAndSelectItems(id.as_ptr(), None, 0) }
}

pub(crate) fn validate_filename(name: &str) -> std::result::Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("empty".to_owned());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("invalid".to_owned());
    }
    if trimmed.ends_with('.') {
        return Err("trailing_dot".to_owned());
    }
    if trimmed.chars().count() > 240 {
        return Err("too_long".to_owned());
    }
    if trimmed.chars().any(|ch| {
        ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err("invalid_chars".to_owned());
    }
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return Err("reserved".to_owned());
    }
    Ok(trimmed.to_owned())
}

fn delete_items(
    ids: &[WorkerItem],
    generation: u64,
    expected: u64,
    indices: &[usize],
    permanent: bool,
) -> std::result::Result<(), String> {
    if generation != expected {
        return Err("Desktop changed".to_owned());
    }
    let mut from = Vec::new();
    let mut seen = Vec::new();
    for &index in indices {
        if seen.contains(&index) {
            continue;
        }
        seen.push(index);
        let Some(item) = ids.get(index) else {
            continue;
        };
        let path = item
            .path
            .clone()
            .or_else(|| shell_name(&item.id, SIGDN_FILESYSPATH).ok());
        let Some(path) = path else {
            continue;
        };
        if path.is_empty() || path.contains('\0') {
            continue;
        }
        from.extend(path.encode_utf16());
        from.push(0);
    }
    if from.is_empty() {
        return Err("No deletable items".to_owned());
    }
    from.push(0);
    let flags = if permanent {
        FOF_NOCONFIRMATION.0 as u16
    } else {
        (FOF_ALLOWUNDO.0 | FOF_WANTNUKEWARNING.0) as u16
    };
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: flags,
        ..Default::default()
    };
    let status = unsafe { SHFileOperationW(&mut op) };
    if status != 0 {
        return Err(format!("SHFileOperationW failed with code {status:#x}"));
    }
    if op.fAnyOperationsAborted.as_bool() {
        return Err("cancelled".to_owned());
    }
    Ok(())
}

fn rename_worker_item(item: &WorkerItem, new_name: &str) -> std::result::Result<(), String> {
    let path = item
        .path
        .clone()
        .or_else(|| shell_name(&item.id, SIGDN_FILESYSPATH).ok())
        .ok_or_else(|| "Item cannot be renamed".to_owned())?;
    rename_item_at_path(Path::new(&path), new_name).map(|_| ())
}

fn rename_item_at_path(source: &Path, new_name: &str) -> std::result::Result<PathBuf, String> {
    let clean = validate_filename(new_name)?;
    let parent = source
        .parent()
        .ok_or_else(|| "Item has no parent directory".to_owned())?;
    let current_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if current_name == clean {
        return Ok(source.to_path_buf());
    }
    let target = parent.join(&clean);
    let case_only = current_name.to_lowercase() == clean.to_lowercase();
    if !case_only && std::fs::symlink_metadata(&target).is_ok() {
        return Err("exists".to_owned());
    }
    std::fs::rename(source, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

fn create_item_in_dir(
    dir: &Path,
    name: &str,
    is_folder: bool,
) -> std::result::Result<PathBuf, String> {
    let clean = validate_filename(name)?;
    let target = dir.join(&clean);
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err("exists".to_owned());
    }
    if is_folder {
        std::fs::create_dir(&target).map_err(|error| error.to_string())?;
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|error| error.to_string())?;
    }
    Ok(target)
}

fn paste_files(sources: &[PathBuf], cut: bool) -> std::result::Result<(), String> {
    let destination =
        crate::native::user_desktop_dir().ok_or_else(|| "Desktop folder unavailable".to_owned())?;
    let mut from = Vec::new();
    for source in sources {
        if source.as_os_str().is_empty() {
            continue;
        }
        let encoded: Vec<u16> = source.as_os_str().encode_wide().collect();
        if encoded.is_empty() || encoded.contains(&0) {
            continue;
        }
        from.extend(encoded);
        from.push(0);
    }
    if from.is_empty() {
        return Err("Clipboard has no valid files".to_owned());
    }
    from.push(0);
    let to: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain([0, 0])
        .collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: if cut { FO_MOVE } else { FO_COPY },
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR(to.as_ptr()),
        fFlags: (FOF_RENAMEONCOLLISION.0 | FOF_ALLOWUNDO.0) as u16,
        ..Default::default()
    };
    let status = unsafe { SHFileOperationW(&mut op) };
    if status != 0 {
        return Err(format!("SHFileOperationW failed with code {status:#x}"));
    }
    if op.fAnyOperationsAborted.as_bool() {
        return Err("cancelled".to_owned());
    }
    Ok(())
}

fn empty_recycle_bin() -> std::result::Result<(), String> {
    match unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), 0) } {
        Ok(()) => Ok(()),
        Err(error)
            if error.code() == E_UNEXPECTED
                || error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) =>
        {
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

const NATIVE_MENU_CLASS: PCWSTR = w!("RustSpaceNativeContextMenuHost");

#[derive(Clone)]
enum ActiveContextMenu {
    Menu3(IContextMenu3),
    Menu2(IContextMenu2),
}

thread_local! {
    static ACTIVE_CONTEXT_MENU: RefCell<Option<ActiveContextMenu>> = const { RefCell::new(None) };
}

struct ActiveMenuGuard;

impl Drop for ActiveMenuGuard {
    fn drop(&mut self) {
        ACTIVE_CONTEXT_MENU.with_borrow_mut(|slot| *slot = None);
    }
}

struct PopupMenuGuard(HMENU);

impl Drop for PopupMenuGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

struct NativeMenuWindow {
    hwnd: HWND,
}

impl NativeMenuWindow {
    fn create() -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(native_menu_wnd_proc),
                hInstance: instance,
                lpszClassName: NATIVE_MENU_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                NATIVE_MENU_CLASS,
                w!("Rust Space Context Menu"),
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
            Ok(Self { hwnd })
        }
    }
}

impl Drop for NativeMenuWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            if let Ok(instance) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(NATIVE_MENU_CLASS, Some(instance.into()));
            }
        }
    }
}

unsafe extern "system" fn native_menu_wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if matches!(
        message,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        let active = ACTIVE_CONTEXT_MENU.with_borrow(|slot| slot.clone());
        match active {
            Some(ActiveContextMenu::Menu3(cm3)) => {
                let mut result = LRESULT(0);
                if unsafe { cm3.HandleMenuMsg2(message, wparam, lparam, Some(&mut result)) }.is_ok()
                {
                    return result;
                }
            }
            Some(ActiveContextMenu::Menu2(cm2))
                if message != WM_MENUCHAR
                    && unsafe { cm2.HandleMenuMsg(message, wparam, lparam) }.is_ok() =>
            {
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn show_native_context_menu(pidl: &Pidl, extended: bool) -> Result<bool> {
    unsafe {
        let menu_window = NativeMenuWindow::create()?;
        let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let parent: IShellFolder = SHBindToParent(pidl.as_ptr(), Some(&mut child_pidl))?;
        if child_pidl.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let child_slice = [child_pidl as *const ITEMIDLIST];
        let cm: IContextMenu = parent.GetUIObjectOf(menu_window.hwnd, &child_slice, None)?;

        let hmenu = PopupMenuGuard(CreatePopupMenu()?);
        let flags = CMF_NORMAL | CMF_EXPLORE | if extended { CMF_EXTENDEDVERBS } else { 0 };
        cm.QueryContextMenu(hmenu.0, 0, 1, 0x7fff, flags).ok()?;

        let active_menu = if let Ok(cm3) = cm.cast::<IContextMenu3>() {
            Some(ActiveContextMenu::Menu3(cm3))
        } else if let Ok(cm2) = cm.cast::<IContextMenu2>() {
            Some(ActiveContextMenu::Menu2(cm2))
        } else {
            None
        };
        ACTIVE_CONTEXT_MENU.with_borrow_mut(|slot| *slot = active_menu);
        let active_guard = ActiveMenuGuard;

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(menu_window.hwnd);
        let cmd = TrackPopupMenuEx(
            hmenu.0,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            pt.x,
            pt.y,
            menu_window.hwnd,
            None,
        );
        let _ = PostMessageW(Some(menu_window.hwnd), WM_NULL, WPARAM(0), LPARAM(0));

        // Clear the thread-local COM pointer BEFORE invoking or destroying the menu/window.
        drop(active_guard);

        let invoked = if cmd.0 > 0 {
            let offset = (cmd.0 as u32 - 1) as usize;
            let info = CMINVOKECOMMANDINFOEX {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
                lpVerb: PCSTR(offset as *const u8),
                lpVerbW: PCWSTR(offset as *const u16),
                nShow: SW_SHOWNORMAL.0,
                ptInvoke: pt,
                ..Default::default()
            };
            match cm.InvokeCommand((&info as *const CMINVOKECOMMANDINFOEX).cast()) {
                Ok(()) => true,
                Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => false,
                Err(error) => return Err(error),
            }
        } else {
            false
        };

        drop(hmenu);
        drop(menu_window);
        Ok(invoked)
    }
}

fn create_data_object(pidls: &[*const ITEMIDLIST]) -> Result<IDataObject> {
    if pidls.is_empty() {
        return Err(Error::from_hresult(E_FAIL));
    }
    unsafe {
        if let Ok(array) = SHCreateShellItemArrayFromIDLists(pidls)
            && let Ok(data_object) = array.BindToHandler::<_, IDataObject>(None, &BHID_DataObject)
        {
            return Ok(data_object);
        }
        if let Ok(data_object) =
            SHCreateDataObject::<Option<&IDataObject>, IDataObject>(None, Some(pidls), None)
        {
            return Ok(data_object);
        }
        let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let parent: IShellFolder = SHBindToParent(pidls[0], Some(&mut child_pidl))?;
        if child_pidl.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let child_slice = [child_pidl as *const ITEMIDLIST];
        parent.GetUIObjectOf(HWND::default(), &child_slice, None)
    }
}

fn start_drag(ids: &[WorkerItem], generation: u64, expected: u64, indices: &[usize]) -> bool {
    if generation != expected {
        return false;
    }
    let mut pidls = Vec::new();
    let mut seen = Vec::new();
    for &index in indices {
        if seen.contains(&index) {
            continue;
        }
        seen.push(index);
        if let Some(item) = ids.get(index) {
            pidls.push(item.id.as_ptr());
        }
    }
    if pidls.is_empty() {
        return false;
    }
    let Ok(data_object) = create_data_object(&pidls) else {
        return false;
    };
    let drop_source = static_drop_source();
    let host_window = NativeMenuWindow::create().ok();
    if let Some(host) = &host_window {
        unsafe {
            let _ = SetForegroundWindow(host.hwnd);
        }
    }
    let mut effect = DROPEFFECT_NONE;
    let hr = unsafe {
        DoDragDrop(
            &data_object,
            &drop_source,
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            &mut effect,
        )
    };
    drop(host_window);
    hr == DRAGDROP_S_DROP && effect == DROPEFFECT_MOVE
}

struct IconBitmap(HBITMAP);

impl Drop for IconBitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

struct MemoryDc(HDC);

impl MemoryDc {
    fn create() -> Option<Self> {
        let dc = unsafe { CreateCompatibleDC(None) };
        (!dc.is_invalid()).then_some(Self(dc))
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

unsafe fn extract_bitmap_rgba(
    bitmap: &IconBitmap,
    max_dim: i32,
    dc_slot: &mut Option<MemoryDc>,
) -> Option<image::RgbaImage> {
    let mut dimensions = BITMAP::default();
    let size = unsafe {
        GetObjectW(
            bitmap.0.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut dimensions as *mut BITMAP).cast()),
        )
    };
    let (width, height) = (dimensions.bmWidth, dimensions.bmHeight);
    if size == 0 || !(1..=max_dim).contains(&width) || !(1..=max_dim).contains(&height) {
        return None;
    }
    if dc_slot.is_none() {
        *dc_slot = MemoryDc::create();
    }
    let dc = dc_slot.as_ref()?;
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut rgba = vec![0; (width * height * 4) as usize];
    if unsafe {
        GetDIBits(
            dc.0,
            bitmap.0,
            0,
            height as u32,
            Some(rgba.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    } != height
    {
        return None;
    }
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(width as u32, height as u32, rgba)
}

fn normalize_thumbnail_alpha(pixels: &mut image::RgbaImage) {
    if pixels.as_raw().chunks_exact(4).all(|pixel| pixel[3] == 0) {
        for pixel in pixels.pixels_mut() {
            pixel.0[3] = 255;
        }
    } else {
        normalize_premultiplied_alpha(pixels);
    }
}

fn premultiply_straight_alpha(pixels: &mut image::RgbaImage) {
    for pixel in pixels.pixels_mut() {
        let alpha = pixel.0[3];
        if alpha == 255 {
            continue;
        }
        if alpha == 0 {
            pixel.0 = [0, 0, 0, 0];
            continue;
        }
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * u16::from(alpha) + 127) / 255) as u8;
        }
    }
}

fn crop_and_resize_square(mut pixels: image::RgbaImage, edge: u32) -> image::RgbaImage {
    let (width, height) = pixels.dimensions();
    if width != height {
        let side = width.min(height);
        let x = (width - side) / 2;
        let y = (height - side) / 2;
        let cropped = image::imageops::crop_imm(&pixels, x, y, side, side);
        pixels =
            image::imageops::resize(&*cropped, edge, edge, image::imageops::FilterType::Triangle);
        normalize_premultiplied_alpha(&mut pixels);
    } else if width != edge {
        pixels =
            image::imageops::resize(&pixels, edge, edge, image::imageops::FilterType::Triangle);
        normalize_premultiplied_alpha(&mut pixels);
    }
    pixels
}

fn read_shell_thumbnail(
    id: &Pidl,
    edge: i32,
    dc_slot: &mut Option<MemoryDc>,
) -> Option<IconPixels> {
    let target_edge = edge.max(1) as u32;
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromIDList(id.as_ptr()).ok()?;
        let bitmap = IconBitmap(
            factory
                .GetImage(
                    SIZE { cx: edge, cy: edge },
                    SIIGBF_THUMBNAILONLY | SIIGBF_CROPTOSQUARE | SIIGBF_BIGGERSIZEOK,
                )
                .ok()?,
        );
        let mut pixels = extract_bitmap_rgba(&bitmap, 512, dc_slot)?;
        normalize_thumbnail_alpha(&mut pixels);
        let pixels = crop_and_resize_square(pixels, target_edge);
        if !pixels.pixels().any(|pixel| pixel.0[3] > 0) {
            return None;
        }
        let width = pixels.width();
        let height = pixels.height();
        Some(IconPixels {
            width,
            height,
            rgba: pixels.into_raw(),
            reduced_rgba: None,
            border_removed: false,
        })
    }
}

fn read_fallback_thumbnail(path: &Path, edge: i32) -> Option<IconPixels> {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)?;
    if !matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp") {
        return None;
    }
    if std::fs::metadata(path).ok()?.len() > MAX_THUMBNAIL_FILE_BYTES {
        return None;
    }
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_THUMBNAIL_DIM);
    limits.max_image_height = Some(MAX_THUMBNAIL_DIM);
    limits.max_alloc = Some(MAX_THUMBNAIL_DECODE_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || width > MAX_THUMBNAIL_DIM
        || height > MAX_THUMBNAIL_DIM
        || u64::from(width) * u64::from(height) > MAX_THUMBNAIL_PIXELS
    {
        return None;
    }
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    let (width, height) = image.dimensions();
    let side = width.min(height);
    if side == 0 {
        return None;
    }
    let x = (width - side) / 2;
    let y = (height - side) / 2;
    let target_edge = edge.max(1) as u32;
    let cropped = image::imageops::crop_imm(&image, x, y, side, side);
    let mut pixels = image::imageops::resize(
        &*cropped,
        target_edge,
        target_edge,
        image::imageops::FilterType::Triangle,
    );
    premultiply_straight_alpha(&mut pixels);
    normalize_premultiplied_alpha(&mut pixels);
    if !pixels.pixels().any(|pixel| pixel.0[3] > 0) {
        return None;
    }
    let width = pixels.width();
    let height = pixels.height();
    Some(IconPixels {
        width,
        height,
        rgba: pixels.into_raw(),
        reduced_rgba: None,
        border_removed: false,
    })
}

fn read_thumbnail(
    id: &Pidl,
    path: Option<&str>,
    edge: i32,
    dc_slot: &mut Option<MemoryDc>,
) -> Option<IconPixels> {
    read_shell_thumbnail(id, edge, dc_slot)
        .or_else(|| path.and_then(|value| read_fallback_thumbnail(Path::new(value), edge)))
}

fn read_icon(
    id: &Pidl,
    edge: i32,
    reduce_plate: bool,
    dc_slot: &mut Option<MemoryDc>,
) -> Option<IconPixels> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromIDList(id.as_ptr()).ok()?;
        let bitmap = IconBitmap(
            factory
                .GetImage(
                    SIZE { cx: edge, cy: edge },
                    SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
                )
                .ok()?,
        );
        let mut pixels = extract_bitmap_rgba(&bitmap, 256, dc_slot)?;
        let (width, height) = (pixels.width() as i32, pixels.height() as i32);
        let border_removed = remove_invalid_shell_border(&mut pixels);
        normalize_premultiplied_alpha(&mut pixels);
        if width.max(height) > edge {
            let ratio = f64::from(edge) / f64::from(width.max(height));
            let target_width = (f64::from(width) * ratio).round().max(1.0) as u32;
            let target_height = (f64::from(height) * ratio).round().max(1.0) as u32;
            pixels = image::imageops::resize(
                &pixels,
                target_width,
                target_height,
                image::imageops::FilterType::Triangle,
            );
            normalize_premultiplied_alpha(&mut pixels);
        }
        let has_artwork = pixels.pixels().any(|pixel| pixel.0[3] > 0);
        if !has_artwork {
            return None;
        }
        let width = pixels.width();
        let height = pixels.height();
        let rgba = pixels.into_raw();
        let reduced_rgba = if reduce_plate {
            reduce_white_plate_rgba(&rgba, width, height)
        } else {
            None
        };
        Some(IconPixels {
            width,
            height,
            rgba,
            reduced_rgba,
            border_removed,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn filesystem_metadata_distinguishes_folders_from_archives_and_reports_size_and_mtime() {
        use std::fs;
        use std::io::Write;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rust-space-file-kinds-{nonce}"));
        fs::create_dir(&root).unwrap();
        let plain_folder = root.join("Projects");
        let dotted_folder = root.join("Saved.zip");
        let archive = root.join("Backup.ZIP");
        fs::create_dir(&plain_folder).unwrap();
        fs::create_dir(&dotted_folder).unwrap();
        let mut file = fs::File::create(&archive).unwrap();
        file.write_all(b"hello world").unwrap();
        drop(file);

        let plain_meta = super::filesystem_meta(plain_folder.to_str().unwrap());
        let dotted_meta = super::filesystem_meta(dotted_folder.to_str().unwrap());
        let archive_meta = super::filesystem_meta(archive.to_str().unwrap());

        fs::remove_file(&archive).unwrap();
        fs::remove_dir(&dotted_folder).unwrap();
        fs::remove_dir(&plain_folder).unwrap();
        fs::remove_dir(&root).unwrap();

        let (plain_dir, plain_mtime, plain_size) = plain_meta.unwrap();
        let (dotted_dir, _, dotted_size) = dotted_meta.unwrap();
        let (archive_dir, archive_mtime, archive_size) = archive_meta.unwrap();

        assert!(plain_dir);
        assert_eq!(plain_size, 0);
        assert!(plain_mtime > 0);
        assert!(dotted_dir);
        assert_eq!(dotted_size, 0);
        assert!(!archive_dir);
        assert!(archive_mtime > 0);
        assert_eq!(archive_size, 11);
    }

    #[test]
    fn stale_generations_cannot_open_a_different_item_at_the_same_index() {
        assert_eq!(super::current_entry(&["new.txt"], 2, 1, 0), None);
        assert_eq!(
            super::current_entry(&["new.txt"], 2, 2, 0),
            Some(&"new.txt")
        );
        assert_eq!(super::current_entry(&["new.txt"], 2, 2, 1), None);
    }

    #[test]
    fn normalize_thumbnail_alpha_repairs_bgrx_zero_alpha_and_preserves_valid_alpha() {
        let mut bgrx = image::RgbaImage::from_pixel(4, 4, image::Rgba([42, 128, 210, 0]));
        super::normalize_thumbnail_alpha(&mut bgrx);
        assert!(bgrx.pixels().all(|pixel| pixel.0 == [42, 128, 210, 255]));

        let mut mixed = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0]));
        mixed.put_pixel(1, 1, image::Rgba([200, 100, 50, 100]));
        super::normalize_thumbnail_alpha(&mut mixed);
        assert_eq!(mixed.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert_eq!(mixed.get_pixel(1, 1).0, [100, 50, 25, 100]);
    }

    #[test]
    fn fallback_thumbnail_crops_non_square_images_with_valid_premultiplied_alpha() {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rust-space-thumb-fallback-{nonce}"));
        fs::create_dir(&root).unwrap();

        // 80x40 image: left/right 20px bands are red, center 40x40 square is green (with semi-transparent row for PNG/WebP).
        let mut rgba = image::RgbaImage::new(80, 40);
        for (x, y, pixel) in rgba.enumerate_pixels_mut() {
            *pixel = if (20..60).contains(&x) {
                if y == 0 {
                    image::Rgba([40, 220, 80, 128])
                } else {
                    image::Rgba([40, 220, 80, 255])
                }
            } else {
                image::Rgba([230, 30, 30, 255])
            };
        }
        let rgb = image::DynamicImage::ImageRgba8(rgba.clone()).to_rgb8();

        let png_path = root.join("sample.png");
        let jpg_path = root.join("sample.jpg");
        let webp_path = root.join("sample.webp");
        let txt_path = root.join("notes.txt");
        rgba.save(&png_path).unwrap();
        rgb.save(&jpg_path).unwrap();
        rgba.save(&webp_path).unwrap();
        fs::write(&txt_path, b"not an image").unwrap();

        for path in [&png_path, &jpg_path, &webp_path] {
            let thumb = super::read_fallback_thumbnail(path, 96)
                .unwrap_or_else(|| panic!("expected thumbnail for {}", path.display()));
            assert_eq!(thumb.width, 96);
            assert_eq!(thumb.height, 96);
            assert_eq!(thumb.rgba.len(), 96 * 96 * 4);
            assert!(thumb.reduced_rgba.is_none());
            assert!(!thumb.border_removed);
            assert!(
                thumb
                    .rgba
                    .chunks_exact(4)
                    .all(|pixel| pixel[..3].iter().all(|channel| *channel <= pixel[3])),
                "expected valid premultiplied alpha for {}",
                path.display()
            );
            // Center pixel must come from the center green region, not the cropped red edges.
            let center = (48 * 96 + 48) * 4;
            assert!(
                thumb.rgba[center + 1] > 180 && thumb.rgba[center] < 90,
                "expected center-cropped green pixel for {}, got {:?}",
                path.display(),
                &thumb.rgba[center..center + 4]
            );
        }
        assert!(super::read_fallback_thumbnail(&txt_path, 96).is_none());

        fs::remove_file(&png_path).unwrap();
        fs::remove_file(&jpg_path).unwrap();
        fs::remove_file(&webp_path).unwrap();
        fs::remove_file(&txt_path).unwrap();
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn validate_filename_accepts_valid_names_and_rejects_illegal_windows_names() {
        assert_eq!(
            super::validate_filename("  notes.txt  ").unwrap(),
            "notes.txt"
        );
        assert_eq!(
            super::validate_filename("เอกสาร งาน.pdf").unwrap(),
            "เอกสาร งาน.pdf"
        );
        assert_eq!(
            super::validate_filename(".gitignore").unwrap(),
            ".gitignore"
        );

        for bad in [
            "",
            "   ",
            ".",
            "..",
            "trailing.",
            "a/b",
            "a\\b",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "line\nbreak",
            "CON",
            "nul.txt",
            "Com1.log",
            "lpt9",
        ] {
            assert!(
                super::validate_filename(bad).is_err(),
                "expected invalid filename for {bad:?}"
            );
        }
    }

    #[test]
    fn create_and_rename_item_helpers_handle_folders_files_collisions_and_case_changes() {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rust-space-file-ops-{nonce}"));
        fs::create_dir(&root).unwrap();

        let folder = super::create_item_in_dir(&root, "Projects", true).unwrap();
        assert!(folder.is_dir());
        assert_eq!(
            super::create_item_in_dir(&root, "projects", true).unwrap_err(),
            "exists"
        );

        let file = super::create_item_in_dir(&root, "notes.txt", false).unwrap();
        assert!(file.is_file());
        assert_eq!(
            super::create_item_in_dir(&root, "notes.txt", false).unwrap_err(),
            "exists"
        );

        // Case-only rename on the same file succeeds.
        let recased = super::rename_item_at_path(&file, "Notes.txt").unwrap();
        assert!(recased.is_file());

        // Renaming onto an existing sibling is rejected.
        let other = super::create_item_in_dir(&root, "other.txt", false).unwrap();
        assert_eq!(
            super::rename_item_at_path(&recased, "OTHER.txt").unwrap_err(),
            "exists"
        );

        // Normal rename moves the file.
        let renamed = super::rename_item_at_path(&recased, "todo.txt").unwrap();
        assert!(renamed.is_file());
        assert!(!recased.exists());

        fs::remove_file(&renamed).unwrap();
        fs::remove_file(&other).unwrap();
        fs::remove_dir(&folder).unwrap();
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    #[ignore = "requires Explorer in the current Windows session"]
    fn reads_desktop_names_and_valid_icon_pixels() {
        let _apartment = super::Apartment::initialize().expect("initialize Shell COM");
        let entries = super::read_desktop().expect("enumerate the Explorer Desktop view");
        assert!(
            entries
                .iter()
                .all(|entry| !entry.meta.name.trim().is_empty())
        );
        let mut dc_slot = None;
        for icon in entries
            .iter()
            .take(12)
            .filter_map(|entry| super::read_icon(&entry.id, 48, true, &mut dc_slot))
        {
            assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
            assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0));
            assert!(
                icon.rgba
                    .chunks_exact(4)
                    .all(|pixel| pixel[..3].iter().all(|channel| *channel <= pixel[3]))
            );
            if let Some(reduced) = &icon.reduced_rgba {
                assert_eq!(reduced.len(), icon.rgba.len());
            }
        }
    }

    #[test]
    #[ignore = "requires Explorer in the current Windows session"]
    fn native_context_menu_populates_shell_items_for_desktop_entry() {
        use windows::Win32::UI::WindowsAndMessaging::GetMenuItemCount;

        let _apartment = super::Apartment::initialize().expect("initialize Shell COM");
        let entries = super::read_desktop().expect("enumerate Desktop entries");
        let first = entries.first().expect("expected at least one Desktop item");
        unsafe {
            let menu_window = super::NativeMenuWindow::create().expect("create menu host window");
            let mut child_pidl: *mut super::ITEMIDLIST = std::ptr::null_mut();
            let parent: super::IShellFolder =
                super::SHBindToParent(first.id.as_ptr(), Some(&mut child_pidl))
                    .expect("bind to parent folder");
            assert!(!child_pidl.is_null());
            let child_slice = [child_pidl as *const super::ITEMIDLIST];
            let cm: super::IContextMenu = parent
                .GetUIObjectOf(menu_window.hwnd, &child_slice, None)
                .expect("get IContextMenu");
            let hmenu = super::PopupMenuGuard(super::CreatePopupMenu().expect("create popup menu"));
            cm.QueryContextMenu(
                hmenu.0,
                0,
                1,
                0x7fff,
                super::CMF_NORMAL | super::CMF_EXPLORE,
            )
            .ok()
            .expect("populate context menu");
            assert!(
                GetMenuItemCount(Some(hmenu.0)) > 0,
                "expected Windows Shell context menu to contain items"
            );
        }
    }

    #[test]
    fn drag_source_query_continue_and_feedback_return_expected_hresults() {
        use super::{IUnknown, Interface};
        let source = super::static_drop_source();
        assert!(source.cast::<IUnknown>().is_ok());
        assert!(source.cast::<super::IDropSource>().is_ok());
        assert!(source.cast::<super::IShellFolder>().is_err());
        unsafe {
            assert_eq!(
                source.QueryContinueDrag(true, super::MK_LBUTTON),
                super::DRAGDROP_S_CANCEL
            );
            assert_eq!(
                source.QueryContinueDrag(false, super::MODIFIERKEYS_FLAGS(0)),
                super::DRAGDROP_S_DROP
            );
            assert_eq!(
                source.QueryContinueDrag(false, super::MK_LBUTTON),
                super::S_OK
            );
            assert_eq!(
                source.GiveFeedback(super::DROPEFFECT_COPY),
                super::DRAGDROP_S_USEDEFAULTCURSORS
            );
        }
    }

    #[test]
    #[ignore = "requires Explorer in the current Windows session"]
    fn creates_ole_data_object_for_desktop_items() {
        let _apartment = super::Apartment::initialize().expect("initialize OLE STA");
        let entries = super::read_desktop().expect("enumerate Desktop entries");
        let pidls: Vec<*const super::ITEMIDLIST> = entries
            .iter()
            .take(2)
            .map(|entry| entry.id.as_ptr())
            .collect();
        assert!(!pidls.is_empty(), "expected at least one Desktop item");
        let _data_object =
            super::create_data_object(&pidls).expect("create IDataObject for Desktop PIDLs");
    }
}
