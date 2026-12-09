use std::ptr::NonNull;
use std::sync::mpsc::{self, Sender, TryRecvError};

use windows::Win32::Foundation::{E_FAIL, E_OUTOFMEMORY, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CSIDL_DESKTOP, IEnumIDList, IFolderView, ILCombine, IPersistFolder2, IShellBrowser,
    IShellItemImageFactory, IShellWindows, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST,
    SEE_MASK_NOASYNC, SHCreateItemFromIDList, SHELLEXECUTEINFOW, SHGetNameFromIDList,
    SID_STopLevelBrowser, SIGDN_NORMALDISPLAY, SIIGBF_ICONONLY, SVGIO_ALLVIEW, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellExecuteExW, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, SW_SHOWNORMAL, TranslateMessage,
};
use windows::core::{Error, Interface, Result};

pub(crate) enum Command {
    Refresh(u64),
    Open {
        generation: u64,
        index: usize,
        request: u64,
    },
}

pub(crate) enum Event {
    Snapshot {
        generation: u64,
        result: std::result::Result<Vec<String>, String>,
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
}

pub(crate) struct IconPixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

pub(crate) fn start(
    send_event: impl Fn(Event) + Send + 'static,
) -> std::io::Result<Sender<Command>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("desktop-shell".into())
        .spawn(move || {
            let apartment = Apartment::initialize();
            let mut generation = 0;
            let mut entries: Vec<Entry> = Vec::new();
            let mut next_icon = 0;
            loop {
                pump_messages();
                let command = match receiver.try_recv() {
                    Ok(command) => command,
                    Err(TryRecvError::Disconnected) => break,
                    Err(TryRecvError::Empty) => {
                        if let Some(entry) = entries.get(next_icon) {
                            if let Some(icon) = read_icon(&entry.id) {
                                send_event(Event::Icon {
                                    generation,
                                    index: next_icon,
                                    icon,
                                });
                            }
                            next_icon += 1;
                            continue;
                        }
                        match receiver.recv_timeout(std::time::Duration::from_millis(200)) {
                            Ok(command) => command,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        }
                    }
                };
                match command {
                    Command::Refresh(id) => {
                        generation = id;
                        entries.clear();
                        next_icon = 0;
                        let result = match &apartment {
                            Ok(_) => read_desktop(),
                            Err(error) => Err(error.clone()),
                        }
                        .map(|new_entries| {
                            entries = new_entries;
                            entries.iter().map(|entry| entry.name.clone()).collect()
                        })
                        .map_err(|error| error.to_string());
                        send_event(Event::Snapshot { generation, result });
                    }
                    Command::Open {
                        generation: expected_generation,
                        index,
                        request,
                    } => {
                        let result =
                            match current_entry(&entries, generation, expected_generation, index) {
                                Some(entry) => {
                                    open_entry(&entry.id).map_err(|error| error.to_string())
                                }
                                None => Err("รายการเปลี่ยนแล้ว กรุณาเปิดแผงใหม่".into()),
                            };
                        send_event(Event::Opened { request, result });
                    }
                }
            }
        })?;
    Ok(sender)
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
    name: String,
    id: Pidl,
}

fn read_desktop() -> Result<Vec<Entry>> {
    // Ask Explorer for its actual Desktop view, which includes shared and virtual items.
    unsafe {
        let shell_windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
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
        let mut entries = Vec::new();
        loop {
            let mut relative = [std::ptr::null_mut()];
            let mut count = 0;
            enumerator.Next(&mut relative, Some(&mut count)).ok()?;
            if count == 0 {
                break;
            }
            let relative = Pidl::new(relative[0])?;
            let id = Pidl::new(ILCombine(Some(parent.as_ptr()), Some(relative.as_ptr())))?;
            let name = SHGetNameFromIDList(id.as_ptr(), SIGDN_NORMALDISPLAY)?;
            if name.is_null() {
                return Err(Error::from_hresult(E_FAIL));
            }
            let display_name = String::from_utf16_lossy(name.as_wide());
            CoTaskMemFree(Some(name.0.cast()));
            entries.push(Entry {
                name: display_name,
                id,
            });
        }
        Ok(entries)
    }
}

fn open_entry(id: &Pidl) -> Result<()> {
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpIDList: id.0.as_ptr().cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // ShellExecute takes the existing item ID and uses its normal default verb.
    unsafe { ShellExecuteExW(&mut info) }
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

impl Drop for MemoryDc {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

fn read_icon(id: &Pidl) -> Option<IconPixels> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromIDList(id.as_ptr()).ok()?;
        let bitmap = IconBitmap(
            factory
                .GetImage(SIZE { cx: 48, cy: 48 }, SIIGBF_ICONONLY)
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
        let dc = MemoryDc(CreateCompatibleDC(None));
        if dc.0.is_invalid() {
            return None;
        }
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
        let mut visible = false;
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            visible |= pixel[3] > 0;
        }
        visible.then_some(IconPixels {
            width: width as u32,
            height: height as u32,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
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
        assert!(entries.iter().all(|entry| !entry.name.trim().is_empty()));
        for icon in entries
            .iter()
            .take(12)
            .filter_map(|entry| super::read_icon(&entry.id))
        {
            assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
            assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0));
        }
    }
}
