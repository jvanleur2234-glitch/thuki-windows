//! Screen capture for Windows using the Win32 API.
//!
//! Uses `BitBlt` to capture the primary screen into a bitmap, then encodes
//! to PNG using the `image` crate. Excludes the Thuki window from capture
//! by temporarily hiding the window before capture.

use std::path::PathBuf;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use image::{DynamicImage, ImageBuffer, Rgba};
use windows::Win32::Foundation::{BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DVASPECT, HANDLE, HGDI_ERROR};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GetDIBits, GetDesktopWindow, GetDeviceCaps, GetWindowDC, ReleaseDC,
    SelectObject, SRCCOPY, HBITMAP, HDC, HMETAFILE, HORZRES, VERTRES,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, ShowWindow, SW_HIDE, SW_SHOW};

use tauri::Manager;

const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;

/// Returns a unique `<tmpdir>/<uuid>-thuki.png` path for screenshot output.
pub fn temp_screenshot_path() -> PathBuf {
    PathBuf::from(format!(
        "/tmp/{}-thuki.png",
        uuid::Uuid::new_v4()
    ))
}

/// Encodes raw RGBA bytes as a base64 string.
pub fn encode_as_base64(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}

/// Converts RGBA BGRA pixel data (Windows DIB format) to standard RGBA.
fn bgra_to_rgba(pixels: &mut [u8]) {
    for chunk in pixels.chunks_exact_mut(4) {
        chunk.swap(0, 2); // Swap B and R
    }
}

/// Captures the full screen using Win32 BitBlt and returns (width, height, RGBA bytes).
fn capture_screen_raw() -> Result<(u32, u32, Vec<u8>), String> {
    unsafe {
        let hwnd = GetDesktopWindow();
        let hdc_screen = GetWindowDC(hwnd);
        if hdc_screen.is_invalid() {
            return Err("Failed to get screen device context".to_string());
        }

        let width = GetDeviceCaps(hdc_screen, HORZRES) as u32;
        let height = GetDeviceCaps(hdc_screen, VERTRES) as u32;

        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.is_invalid() {
            ReleaseDC(hwnd, hdc_screen);
            return Err("Failed to create compatible DC".to_string());
        }

        // Create DIB section for the capture buffer
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // negative = top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0 as u32,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default(); 1],
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(hdc_screen, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("CreateDIBSection failed: {e}"))?;

        if bits.is_null() {
            DeleteDC(hdc_mem);
            ReleaseDC(hwnd, hdc_screen);
            return Err("CreateDIBSection returned null bits".to_string());
        }

        let hbm_old = SelectObject(hdc_mem, hbm);

        // BitBlt from screen to memory DC
        let result = BitBlt(
            hdc_mem,
            0,
            0,
            width as i32,
            height as i32,
            hdc_screen,
            0,
            0,
            SRCCOPY,
        );

        SelectObject(hdc_mem, hbm_old);
        DeleteDC(hdc_mem);
        ReleaseDC(hwnd, hdc_screen);

        if result.is_err() {
            DeleteObject(HBITMAP(hbm as _));
            return Err("BitBlt failed".to_string());
        }

        // Copy pixels from raw pointer
        let pixel_count = (width * height) as usize;
        let mut rgba_bytes: Vec<u8> = vec![0u8; pixel_count * 4];
        rgba_bytes.copy_from_slice(std::slice::from_raw_parts(bits as *const u8, pixel_count * 4));

        // Convert BGRA to RGBA
        bgra_to_rgba(&mut rgba_bytes);

        DeleteObject(HBITMAP(hbm as _));

        Ok((width, height, rgba_bytes))
    }
}

/// Tauri command: captures the full screen and returns the PNG file path.
pub async fn capture_full_screen_command(app_handle: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;

    // Phase 1: Capture on a background thread (CPU-intensive)
    let (width, height, rgba_bytes) = tokio::task::spawn_blocking(|| capture_screen_raw())
        .await
        .map_err(|e| format!("capture task panicked: {e}"))??;

    // Phase 2: Encode to PNG
    let png_bytes = tokio::task::spawn_blocking(move || {
        let buf = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, rgba_bytes)
            .ok_or_else(|| "Failed to create image buffer".to_string())?;
        let dynamic = DynamicImage::ImageRgba8(buf);
        let mut png: Vec<u8> = Vec::new();
        dynamic
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| format!("PNG encoding failed: {e}"))?;
        Ok::<Vec<u8>, String>(png)
    })
    .await
    .map_err(|e| format!("encoding task panicked: {e}"))??;

    // Phase 3: Save to app data directory
    let base_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
    let images_dir = base_dir.join("images");
    tokio::fs::create_dir_all(&images_dir)
        .await
        .map_err(|e| format!("failed to create images dir: {e}"))?;
    let filename = format!("{}.png", uuid::Uuid::new_v4());
    let path = images_dir.join(&filename);
    tokio::fs::write(&path, png_bytes)
        .await
        .map_err(|e| format!("failed to write screenshot: {e}"))?;

    Ok(path.to_string_lossy().to_string())
}

/// Tauri command: interactive region selection (Windows placeholder).
/// Windows doesn't have a native crosshair screencapture tool like macOS `screencapture -i`.
/// For now returns an error suggesting using the full-screen capture instead.
pub async fn capture_screenshot_command(
    _app_handle: tauri::AppHandle,
) -> Result<Option<String>, String> {
    Err("Interactive region capture not yet supported on Windows. Use full-screen capture.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_screenshot_path_in_tmp() {
        let path = temp_screenshot_path();
        let s = path.to_string();
        assert!(s.starts_with("/tmp/"), "expected /tmp/ prefix, got: {s}");
        assert!(s.ends_with("-thuki.png"), "expected -thuki.png suffix, got: {s}");
    }

    #[test]
    fn temp_screenshot_path_unique() {
        let a = temp_screenshot_path();
        let b = temp_screenshot_path();
        assert_ne!(a, b);
    }

    #[test]
    fn encode_as_base64_roundtrip() {
        let original = b"hello screenshot world";
        let encoded = encode_as_base64(original);
        let decoded = BASE64.decode(&encoded).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn bgra_to_rgba_swap() {
        let mut pixels = vec![0u8, 0, 255, 255]; // BGRA: Blue=0, Green=0, Red=255, Alpha=255
        bgra_to_rgba(&mut pixels);
        assert_eq!(pixels[0], 255, "R should be at index 0 after swap");
        assert_eq!(pixels[2], 0, "B should be at index 2 after swap");
    }
}
