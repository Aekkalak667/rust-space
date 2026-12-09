use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::SystemTime;

use image::{ImageReader, RgbImage};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{DSS_ENABLED, DesktopWallpaper, IDesktopWallpaper};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result};

use crate::theme::Sample;

#[derive(Clone, Copy)]
pub(crate) struct Request {
    pub(crate) generation: u64,
    pub(crate) screen_point: Option<(i32, i32)>,
}

#[derive(Default)]
pub(crate) struct Appearance {
    pub(crate) sample: Sample,
    pub(crate) frosted: Option<RgbImage>,
}

#[derive(Eq, PartialEq)]
enum Source {
    Picture(PathBuf, Option<SystemTime>, u64, COLORREF),
    Solid(COLORREF),
    Unavailable,
}

pub(crate) fn start(
    reply: impl Fn(u64, Arc<Appearance>) + Send + 'static,
) -> std::io::Result<mpsc::Sender<Request>> {
    let (sender, receiver) = mpsc::channel::<Request>();
    std::thread::Builder::new()
        .name("desktop-wallpaper".into())
        .spawn(move || {
            let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
            let mut cache = (Source::Unavailable, Arc::new(Appearance::default()));
            while let Ok(mut request) = receiver.recv() {
                while let Ok(recent) = receiver.try_recv() {
                    request = recent;
                }
                let source = if initialized {
                    query(request.screen_point).unwrap_or(Source::Unavailable)
                } else {
                    Source::Unavailable
                };
                if source != cache.0 {
                    let appearance = match &source {
                        Source::Picture(path, _, _, solid) => {
                            decode(path).unwrap_or_else(|_| from_solid(*solid))
                        }
                        Source::Solid(solid) => from_solid(*solid),
                        Source::Unavailable => Appearance::default(),
                    };
                    cache = (source, Arc::new(appearance));
                }
                reply(request.generation, cache.1.clone());
            }
            if initialized {
                unsafe { CoUninitialize() };
            }
        })?;
    Ok(sender)
}

fn from_solid(color: COLORREF) -> Appearance {
    let [red, green, blue, _] = color.0.to_le_bytes();
    Appearance {
        sample: Sample::from_pixels([[red, green, blue]]),
        frosted: None,
    }
}

fn query(screen_point: Option<(i32, i32)>) -> Result<Source> {
    unsafe {
        let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        let solid = desktop.GetBackgroundColor()?;
        if desktop
            .GetStatus()
            .is_ok_and(|status| status.0 & DSS_ENABLED.0 == 0)
        {
            return Ok(Source::Solid(solid));
        }
        let monitor = monitor_id(&desktop, screen_point);
        let id = monitor
            .as_ref()
            .map_or(PCWSTR::null(), |id| PCWSTR(id.as_ptr()));
        let path = desktop
            .GetWallpaper(id)
            .ok()
            .map(take_string)
            .unwrap_or_default();
        if path.is_empty() {
            return Ok(Source::Solid(solid));
        }
        let path = PathBuf::from(OsString::from_wide(&path));
        let metadata = std::fs::metadata(&path).ok();
        let modified = metadata.as_ref().and_then(|info| info.modified().ok());
        let size = metadata.map_or(0, |info| info.len());
        Ok(Source::Picture(path, modified, size, solid))
    }
}

fn monitor_id(desktop: &IDesktopWallpaper, point: Option<(i32, i32)>) -> Option<HSTRING> {
    let (x, y) = point?;
    unsafe {
        for index in 0..desktop.GetMonitorDevicePathCount().ok()? {
            let Ok(pointer) = desktop.GetMonitorDevicePathAt(index) else {
                continue;
            };
            let id = HSTRING::from_wide(&take_string(pointer));
            if let Ok(monitor) = desktop.GetMonitorRECT(PCWSTR(id.as_ptr()))
                && (monitor.left..monitor.right).contains(&x)
                && (monitor.top..monitor.bottom).contains(&y)
            {
                return Some(id);
            }
        }
    }
    None
}

fn take_string(pointer: PWSTR) -> Vec<u16> {
    if pointer.is_null() {
        return Vec::new();
    }
    unsafe {
        let value = pointer.as_wide().to_vec();
        CoTaskMemFree(Some(pointer.0.cast()));
        value
    }
}

fn decode(path: &Path) -> image::ImageResult<Appearance> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let preview = reader.decode()?.thumbnail(224, 144);
    let sample = Sample::from_pixels(preview.to_rgb8().pixels().map(|pixel| pixel.0));
    Ok(Appearance {
        sample,
        frosted: Some(preview.blur(8.0).to_rgb8()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_color_of_a_solid_windows_desktop() {
        let tone = from_solid(COLORREF(0x1cb7e0));
        assert_eq!(tone.sample.accent, [224, 183, 28]);
        assert!(tone.frosted.is_none());
    }

    #[test]
    #[ignore = "requires Windows desktop personalization in the current session"]
    fn reads_the_live_windows_wallpaper_or_solid_color() {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        initialized.ok().expect("initialize wallpaper COM");
        let source = query(Some((50, 50)));
        unsafe { CoUninitialize() };
        match source.expect("read Windows wallpaper") {
            Source::Picture(path, _, _, _) => {
                let appearance = decode(&path).expect("decode current wallpaper");
                let image = appearance.frosted.expect("generate sample");
                assert!(image.width() <= 224 && image.height() <= 144);
            }
            Source::Solid(_) => (),
            Source::Unavailable => panic!("Windows returned neither a wallpaper nor a solid color"),
        }
    }
}
