use std::collections::VecDeque;
use std::os::windows::fs::FileTypeExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::time::UNIX_EPOCH;

use windows::Win32::Foundation::{E_FAIL, E_OUTOFMEMORY, HANDLE, HWND, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC,
};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
};
use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CSIDL_DESKTOP, FO_DELETE, FOF_ALLOWUNDO, FOF_WANTNUKEWARNING, IEnumIDList, IFolderView,
    ILCombine, IPersistFolder2, IShellBrowser, IShellFolder, IShellItem, IShellItemImageFactory,
    IShellWindows, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS,
    SHCreateItemFromIDList, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW, SHFileOperationW,
    SHGetDesktopFolder, SHGetNameFromIDList, SHOpenFolderAndSelectItems, SID_STopLevelBrowser,
    SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SVGIO_ALLVIEW, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    ShellExecuteExW, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT, SW_SHOWNORMAL, TranslateMessage,
};
use windows::core::{Error, Interface, PCWSTR, Result};

use crate::catalog::FileMeta;
use crate::icon_treatment::{
    normalize_premultiplied_alpha, reduce_white_plate_rgba, remove_invalid_shell_border,
};

pub(crate) enum Command {
    Refresh(u64),
    LoadIcons {
        generation: u64,
        items: Vec<(usize, i32, bool)>,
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
    DeleteToRecycleBin {
        generation: u64,
        index: usize,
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
        icon: IconPixels,
    },
    Opened {
        request: u64,
        result: std::result::Result<(), String>,
    },
    Deleted {
        request: u64,
        result: std::result::Result<(), String>,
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
            let mut ids: Vec<Pidl> = Vec::new();
            let mut pending: VecDeque<(usize, i32, bool)> = VecDeque::new();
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
                                .map(|entry| (entry.id, entry.meta))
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
                            .and_then(|pidl| {
                                open_entry(pidl, None).map_err(|error| error.to_string())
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
                            .and_then(|pidl| {
                                open_entry(pidl, Some(&verb)).map_err(|error| error.to_string())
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
                            .and_then(|pidl| reveal_entry(pidl).map_err(|error| error.to_string()));
                        send_event(Event::Opened { request, result });
                    }
                    Ok(Command::DeleteToRecycleBin {
                        generation: revision,
                        index,
                        request,
                    }) => {
                        let result = current_entry(&ids, generation, revision, index)
                            .ok_or_else(|| "Desktop changed".to_owned())
                            .and_then(delete_to_recycle_bin);
                        send_event(Event::Deleted { request, result });
                    }
                    Ok(Command::Shutdown) | Err(TryRecvError::Disconnected) => break,
                    Err(TryRecvError::Empty) => {
                        if let Some((index, edge, reduce_plate)) = pending.pop_front() {
                            if let Some(icon) = ids
                                .get(index)
                                .and_then(|id| read_icon(id, edge, reduce_plate, &mut icon_dc))
                            {
                                send_event(Event::Icon {
                                    generation,
                                    index,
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
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        }
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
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

struct Entry {
    meta: FileMeta,
    id: Pidl,
}

fn read_desktop() -> Result<Vec<Entry>> {
    read_desktop_from_explorer().or_else(|_| read_desktop_from_shell_folder())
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

fn delete_to_recycle_bin(id: &Pidl) -> std::result::Result<(), String> {
    let path = shell_name(id, SIGDN_FILESYSPATH)
        .map_err(|_| "Item cannot be moved to the Recycle Bin".to_owned())?;
    if path.is_empty() || path.contains('\0') {
        return Err("Invalid filesystem path".to_owned());
    }
    // SHFileOperationW expects a double-null-terminated UTF-16 string list.
    let from: Vec<u16> = path.encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_WANTNUKEWARNING.0) as u16,
        ..Default::default()
    };
    let status = unsafe { SHFileOperationW(&mut op) };
    if status != 0 {
        return Err(format!("SHFileOperationW failed with code {status:#x}"));
    }
    if op.fAnyOperationsAborted.as_bool() {
        return Err("Delete cancelled".to_owned());
    }
    Ok(())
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
        let mut dimensions = BITMAP::default();
        let size = GetObjectW(
            bitmap.0.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut dimensions as *mut BITMAP).cast()),
        );
        let (width, height) = (dimensions.bmWidth, dimensions.bmHeight);
        if size == 0 || !(1..=256).contains(&width) || !(1..=256).contains(&height) {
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
        if GetDIBits(
            dc.0,
            bitmap.0,
            0,
            height as u32,
            Some(rgba.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        ) != height
        {
            return None;
        }
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let mut pixels = image::RgbaImage::from_raw(width as u32, height as u32, rgba)?;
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
}
