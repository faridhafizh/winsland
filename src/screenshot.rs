use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use image::{DynamicImage, GenericImageView};
use windows::core::w;
use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{
    GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

use crate::config::SCREENSHOT_MAX_DIM;

const CF_BITMAP: u32 = 2;
const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;

/// Gambar screenshot siap-render: RGBA premultiplied (format internal tiny-skia).
#[derive(Clone)]
pub struct ScreenshotImage {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA, panjang = width * height * 4.
    pub premultiplied_rgba: Vec<u8>,
}

impl std::fmt::Debug for ScreenshotImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenshotImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Cari file screenshot terbaru di folder Pictures\Screenshots yang
/// dimodifikasi maks. `max_age` lalu. File yang sama dengan `exclude`
/// (screenshot sebelumnya) dilewati.
pub fn latest_screenshot_file(
    exclude: Option<&Path>,
    max_age: Duration,
) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        dirs.push(Path::new(&profile).join("Pictures").join("Screenshots"));
    }
    if let Ok(onedrive_pics) = std::env::var("OneDrive") {
        dirs.push(
            Path::new(&onedrive_pics)
                .join("Pictures")
                .join("Screenshots"),
        );
    }

    let mut best: Option<(SystemTime, PathBuf)> = None;
    for dir in &dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if exclude == Some(path.as_path()) {
                continue;
            }
            let ext_ok = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| {
                    let e = e.to_ascii_lowercase();
                    matches!(e.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp")
                })
                .unwrap_or(false);
            if !ext_ok {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let Ok(modified) = meta.modified() else { continue };
            if modified.elapsed().map_or(true, |age| age > max_age) {
                continue;
            }
            if best
                .as_ref()
                .map_or(true, |(best_time, _)| modified > *best_time)
            {
                best = Some((modified, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// Ambil gambar screenshot: utamakan file terbaru, fallback ke clipboard.
/// Mengembalikan (gambar, path file bila sumbernya file).
pub fn capture_screenshot(
    exclude_file: Option<&Path>,
) -> Option<(Arc<ScreenshotImage>, Option<PathBuf>)> {
    // Beri jeda singkat: file/clipboard kadang sedikit mendahului toast.
    for _ in 0..6 {
        if let Some(path) = latest_screenshot_file(exclude_file, Duration::from_secs(20)) {
            if let Some(img) = image_from_file(&path) {
                return Some((img, Some(path)));
            }
        }
        if let Some(img) = image_from_clipboard() {
            return Some((img, None));
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    None
}

pub fn image_from_file(path: &Path) -> Option<Arc<ScreenshotImage>> {
    // File bisa masih ditulis Snipping Tool; coba beberapa kali.
    for _ in 0..5 {
        match image::open(path) {
            Ok(img) => return Some(to_screenshot_image(img)),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    None
}

pub fn image_from_clipboard() -> Option<Arc<ScreenshotImage>> {
    unsafe {
        OpenClipboard(HWND::default()).ok()?;
        let result = image_from_clipboard_locked();
        let _ = CloseClipboard();
        result
    }
}

unsafe fn image_from_clipboard_locked() -> Option<Arc<ScreenshotImage>> {
    unsafe {
        // 1. Format "PNG" (ditaruh Snipping Tool & banyak aplikasi modern).
        let png_format = RegisterClipboardFormatW(w!("PNG"));
        if png_format != 0 && IsClipboardFormatAvailable(png_format).is_ok() {
            if let Ok(handle) = GetClipboardData(png_format) {
                if let Some(bytes) = read_global_memory(HGLOBAL(handle.0)) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        return Some(to_screenshot_image(img));
                    }
                }
            }
        }

        // 2. CF_DIBV5 / CF_DIB: HGLOBAL berisi struktur DIB -> bungkus jadi BMP.
        for format in [CF_DIBV5, CF_DIB] {
            if IsClipboardFormatAvailable(format).is_ok() {
                if let Ok(handle) = GetClipboardData(format) {
                    if let Some(dib) = read_global_memory(HGLOBAL(handle.0)) {
                        if let Ok(img) =
                            image::load_from_memory(&dib_to_bmp_bytes(&dib))
                        {
                            return Some(to_screenshot_image(img));
                        }
                    }
                }
            }
        }

        // 3. CF_BITMAP: handle HBITMAP -> salin piksel lewat GetDIBits.
        if IsClipboardFormatAvailable(CF_BITMAP).is_ok() {
            if let Ok(handle) = GetClipboardData(CF_BITMAP) {
                return bitmap_handle_to_image(HBITMAP(handle.0 as *mut c_void));
            }
        }
        None
    }
}

unsafe fn read_global_memory(hmem: HGLOBAL) -> Option<Vec<u8>> {
    unsafe {
        if hmem.0.is_null() {
            return None;
        }
        let size = GlobalSize(hmem);
        if size == 0 {
            return None;
        }
        let locked = GlobalLock(hmem);
        if locked.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(locked as *const u8, size);
        let bytes = slice.to_vec();
        let _ = GlobalUnlock(hmem);
        Some(bytes)
    }
}

fn dib_to_bmp_bytes(dib: &[u8]) -> Vec<u8> {
    if dib.len() < 4 {
        return dib.to_vec();
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().unwrap()) as usize;
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0u8; 4]); // reserved
    bmp.extend_from_slice(&((14 + header_size) as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    bmp
}

unsafe fn bitmap_handle_to_image(hbitmap: HBITMAP) -> Option<Arc<ScreenshotImage>> {
    unsafe {
        let mut bm = BITMAP::default();
        let got = GetObjectW(
            HGDIOBJ(hbitmap.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        );
        if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            return None;
        }
        let width = bm.bmWidth as u32;
        let height = bm.bmHeight as u32;

        let hdc: HDC = GetDC(HWND::default());
        if hdc.is_invalid() {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buffer = vec![0u8; (width * height * 4) as usize];
        let lines = GetDIBits(
            hdc,
            hbitmap,
            0,
            height,
            Some(buffer.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(HWND::default(), hdc);
        if lines == 0 {
            return None;
        }

        // GetDIBits menghasilkan BGRA tak-premultiplied; konversi ke premultiplied RGBA.
        for px in buffer.chunks_exact_mut(4) {
            let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
            let alpha = if a == 0 { 255 } else { a };
            px[0] = ((r as u32 * alpha as u32) / 255) as u8;
            px[1] = ((g as u32 * alpha as u32) / 255) as u8;
            px[2] = ((b as u32 * alpha as u32) / 255) as u8;
            px[3] = alpha;
        }
        Some(Arc::new(ScreenshotImage {
            width,
            height,
            premultiplied_rgba: buffer,
        }))
    }
}

fn to_screenshot_image(img: DynamicImage) -> Arc<ScreenshotImage> {
    let img = if img.width().max(img.height()) > SCREENSHOT_MAX_DIM {
        img.thumbnail(SCREENSHOT_MAX_DIM, SCREENSHOT_MAX_DIM)
    } else {
        img
    };
    let (width, height) = img.dimensions();
    let rgba = img.to_rgba8();
    let mut premultiplied = Vec::with_capacity(rgba.as_raw().len());
    for px in rgba.pixels() {
        let [r, g, b, a] = px.0;
        if a == 255 {
            premultiplied.extend_from_slice(&[r, g, b, a]);
        } else if a == 0 {
            premultiplied.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            let a32 = a as u32;
            premultiplied.push(((r as u32 * a32) / 255) as u8);
            premultiplied.push(((g as u32 * a32) / 255) as u8);
            premultiplied.push(((b as u32 * a32) / 255) as u8);
            premultiplied.push(a);
        }
    }
    Arc::new(ScreenshotImage {
        width,
        height,
        premultiplied_rgba: premultiplied,
    })
}
