use std::ffi::OsString;
use std::io::{Cursor, Read, Seek};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::SystemTime;

use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, codecs::jpeg::JpegEncoder};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{DSS_ENABLED, DesktopWallpaper, IDesktopWallpaper};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result};

use crate::theme::Sample;

pub(crate) struct Request {
    pub(crate) generation: u64,
    pub(crate) screen_point: Option<(i32, i32)>,
    pub(crate) artwork: i32,
    pub(crate) imported: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct Appearance {
    pub(crate) sample: Sample,
    pub(crate) frosted: Option<RgbImage>,
    pub(crate) artwork: bool,
}

const ARTWORK: [&[u8]; 6] = [
    include_bytes!("../ui/assets/wallpapers/violet-station.jpg"),
    include_bytes!("../ui/assets/wallpapers/morning-terraces.jpg"),
    include_bytes!("../ui/assets/wallpapers/alpine-mist.jpg"),
    include_bytes!("../ui/assets/wallpapers/silent-orbit.jpg"),
    include_bytes!("../ui/assets/wallpapers/paper-dunes.jpg"),
    include_bytes!("../ui/assets/wallpapers/indigo-glass.jpg"),
];
pub(crate) const FIRST_IMPORTED_ARTWORK: i32 = ARTWORK.len() as i32;

#[derive(Eq, PartialEq)]
enum Source {
    Artwork(usize),
    Imported(PathBuf),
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
                let artwork = usize::try_from(request.artwork)
                    .ok()
                    .filter(|index| *index < ARTWORK.len());
                let source = if let Some(path) = request.imported {
                    Source::Imported(path)
                } else if let Some(index) = artwork {
                    Source::Artwork(index)
                } else if initialized {
                    query(request.screen_point).unwrap_or(Source::Unavailable)
                } else {
                    Source::Unavailable
                };
                if source != cache.0 {
                    let appearance = match &source {
                        Source::Artwork(index) => decode_artwork(*index).unwrap_or_default(),
                        Source::Imported(path) => read_imported(&path)
                            .and_then(|image| image.decode())
                            .map(artwork_appearance)
                            .unwrap_or_default(),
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

pub(crate) fn apply_to_windows(
    index: usize,
    directory: PathBuf,
    imported: Option<PathBuf>,
    reply: impl FnOnce(bool) + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("apply-desktop-wallpaper".into())
        .spawn(move || {
            let applied = (|| -> std::result::Result<(), Box<dyn std::error::Error>> {
                let path = match imported {
                    Some(path) => path,
                    None => {
                        let image = ARTWORK.get(index).ok_or_else(|| {
                            std::io::Error::new(
                                std::io::ErrorKind::InvalidInput,
                                "Unknown wallpaper",
                            )
                        })?;
                        std::fs::create_dir_all(&directory)?;
                        let path = directory.join(format!("rust-space-{}.jpg", index + 1));
                        if std::fs::read(&path).ok().as_deref() != Some(*image) {
                            std::fs::write(&path, image)?;
                        }
                        path
                    }
                };
                let path = HSTRING::from_wide(&path.as_os_str().encode_wide().collect::<Vec<_>>());
                unsafe {
                    CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                    let result = CoCreateInstance::<_, IDesktopWallpaper>(
                        &DesktopWallpaper,
                        None,
                        CLSCTX_ALL,
                    )
                    .and_then(|desktop| {
                        desktop.SetWallpaper(PCWSTR::null(), PCWSTR(path.as_ptr()))
                    });
                    CoUninitialize();
                    result?;
                }
                Ok(())
            })();
            reply(applied.is_ok());
        })?;
    Ok(())
}

pub(crate) fn imported_path(directory: &Path, id: i32, thumbnail: bool) -> PathBuf {
    let suffix = if thumbnail { "-thumb" } else { "" };
    directory.join(format!("imported-{id}{suffix}.jpg"))
}

fn read_imported(
    path: &Path,
) -> image::ImageResult<ImageReader<std::io::BufReader<std::fs::File>>> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP)
    ) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Unsupported image format",
        )
        .into());
    }
    Ok(limited_reader(reader))
}

pub(crate) fn import(
    source: PathBuf,
    directory: PathBuf,
    id: i32,
    reply: impl FnOnce(bool) + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("import-wallpaper".into())
        .spawn(move || {
            let result = (|| -> image::ImageResult<()> {
                let mut decoder = read_imported(&source)?.into_decoder()?;
                let orientation = decoder.orientation().ok();
                let mut original = DynamicImage::from_decoder(decoder)?;
                if let Some(orientation) = orientation {
                    original.apply_orientation(orientation);
                }
                let original = original.thumbnail(3840, 2160);
                let thumb = original.thumbnail(384, 240);
                std::fs::create_dir_all(&directory)?;
                write_jpeg(&imported_path(&directory, id, true), &thumb, 86)?;
                write_jpeg(&imported_path(&directory, id, false), &original, 92)?;
                Ok(())
            })();
            reply(result.is_ok());
        })?;
    Ok(())
}

fn write_jpeg(path: &Path, image: &DynamicImage, quality: u8) -> image::ImageResult<()> {
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temporary)?;
    let pixels = image.to_rgb8();
    JpegEncoder::new_with_quality(&mut file, quality).encode(
        pixels.as_raw(),
        pixels.width(),
        pixels.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(temporary, path)?;
    Ok(())
}

fn from_solid(color: COLORREF) -> Appearance {
    let [red, green, blue, _] = color.0.to_le_bytes();
    Appearance {
        sample: Sample::from_pixels([[red, green, blue]]),
        frosted: None,
        artwork: false,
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
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let preview = limited_reader(reader).decode()?.thumbnail(224, 144);
    let sample = Sample::from_pixels(preview.to_rgb8().pixels().map(|pixel| pixel.0));
    Ok(Appearance {
        sample,
        frosted: Some(preview.blur(8.0).to_rgb8()),
        artwork: false,
    })
}

fn limited_reader<T: Read + Seek + std::io::BufRead>(mut reader: ImageReader<T>) -> ImageReader<T> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    reader
}

fn decode_artwork(index: usize) -> image::ImageResult<Appearance> {
    let reader = ImageReader::with_format(Cursor::new(ARTWORK[index]), image::ImageFormat::Jpeg);
    Ok(artwork_appearance(limited_reader(reader).decode()?))
}

fn artwork_appearance(image: DynamicImage) -> Appearance {
    let preview = image.thumbnail(1152, 720);
    let sample_image = preview.thumbnail(160, 100).into_rgb8();
    Appearance {
        sample: Sample::from_pixels(sample_image.pixels().map(|pixel| pixel.0)),
        frosted: Some(preview.into_rgb8()),
        artwork: true,
    }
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
    fn all_bundled_wallpapers_decode_at_panel_resolution() {
        for index in 0..ARTWORK.len() {
            let image = decode_artwork(index).unwrap().frosted.unwrap();
            assert!(image.width() <= 1152 && image.height() <= 720);
        }
    }

    #[test]
    fn a_personal_wallpaper_is_copied_with_a_small_preview() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("rust-space-wallpaper-test-{nonce}"));
        std::fs::create_dir(&directory).unwrap();
        let source = directory.join("sample.jpg");
        std::fs::write(&source, ARTWORK[0]).unwrap();
        let (sender, receiver) = mpsc::channel();
        let id = FIRST_IMPORTED_ARTWORK;
        import(source.clone(), directory.clone(), id, move |ok| {
            let _ = sender.send(ok);
        })
        .unwrap();
        assert!(
            receiver
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
        );
        let image = imported_path(&directory, id, false);
        let thumb = imported_path(&directory, id, true);
        let preview = image::image_dimensions(&thumb).unwrap();
        assert!(preview.0 <= 384 && preview.1 <= 240);
        std::fs::remove_file(source).unwrap();
        assert!(read_imported(&image).unwrap().decode().is_ok());
        std::fs::remove_file(image).unwrap();
        std::fs::remove_file(thumb).unwrap();
        std::fs::remove_dir(directory).unwrap();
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
            Source::Artwork(_) | Source::Imported(_) => unreachable!(),
            Source::Unavailable => panic!("Windows returned neither a wallpaper nor a solid color"),
        }
    }
}
