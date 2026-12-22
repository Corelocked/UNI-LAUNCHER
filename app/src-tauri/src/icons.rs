//! Real launcher icons. Each platform's installed launcher (Steam, Epic, the
//! Xbox app...) is asked for its icon through the Windows shell, the same way
//! Explorer draws it, and cached as a PNG next to the artwork. Nothing is
//! bundled: if a launcher is not installed, the UI falls back to a monogram.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ugl_core::{ClientApp, PlatformConnector, PlatformId};

const SIZE: i32 = 96;

#[derive(Debug, Clone, Serialize)]
pub struct PlatformIcon {
    pub platform: PlatformId,
    pub path: PathBuf,
    /// Changes when the file is rewritten (cache busting in the webview).
    pub version: u64,
}

/// Extract the icons of all installed launchers into `dir`. Blocking.
pub fn extract_all(connectors: &[Arc<dyn PlatformConnector>], dir: &Path) -> Vec<PlatformIcon> {
    let mut out = Vec::new();
    for c in connectors {
        let Some(app) = c.client_app() else { continue };
        let path = dir.join(format!("platform-{}.png", c.id().as_str()));
        let img = match &app {
            ClientApp::IconFile(file) => image::open(file)
                .ok()
                .map(|i| i.resize(SIZE as u32, SIZE as u32, image::imageops::FilterType::Lanczos3).to_rgba8()),
            _ => os::icon(&app, SIZE),
        };
        let Some(img) = img else {
            tracing::debug!(platform = %c.id(), ?app, "no icon");
            continue;
        };
        let mut png = Vec::new();
        if img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).is_err() {
            continue;
        }
        // Only rewrite when the icon changed (launcher updates).
        if std::fs::read(&path).ok().as_deref() != Some(png.as_slice()) && std::fs::write(&path, &png).is_err() {
            continue;
        }
        let version = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        out.push(PlatformIcon { platform: c.id(), path, version });
    }
    out
}

#[cfg(windows)]
mod os {
    use image::RgbaImage;
    use ugl_core::ClientApp;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW,
        HGDIOBJ, ReleaseDC,
    };
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY};
    use windows::core::HSTRING;

    pub fn icon(app: &ClientApp, size: i32) -> Option<RgbaImage> {
        let name = match app {
            ClientApp::Exe(path) => path.display().to_string(),
            ClientApp::Packaged { aumid } => format!(r"shell:AppsFolder\{aumid}"),
            ClientApp::IconFile(_) => return None,
        };
        // SAFETY: plain Win32/COM calls on this thread; every handle we get is released below.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            // The shell sometimes fails while it is still filling its icon cache.
            let img = (0..4).find_map(|attempt| {
                if attempt > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(150 * attempt));
                }
                render(&name, size)
            });
            if com.is_ok() {
                CoUninitialize();
            }
            img
        }
    }

    unsafe fn render(name: &str, size: i32) -> Option<RgbaImage> {
        unsafe {
            let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None).ok()?;
            let hbmp = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY).ok()?;
            let obj = HGDIOBJ(hbmp.0);
            let mut bm = BITMAP::default();
            let got = GetObjectW(obj, size_of::<BITMAP>() as i32, Some((&raw mut bm).cast()));
            let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
            let mut pixels = vec![0u8; (w.max(0) * h * 4) as usize];
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down rows
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = GetDC(None);
            let lines = if got > 0 && w > 0 && h > 0 {
                GetDIBits(dc, hbmp, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS)
            } else {
                0
            };
            ReleaseDC(None, dc);
            let _ = DeleteObject(obj);
            if lines != h || w == 0 {
                return None;
            }
            // Premultiplied BGRA → straight RGBA.
            for px in pixels.as_chunks_mut::<4>().0 {
                let a = px[3];
                let (b, g, r) = (px[0], px[1], px[2]);
                let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
                px[0] = un(r);
                px[1] = un(g);
                px[2] = un(b);
            }
            if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
                return None;
            }
            RgbaImage::from_raw(w as u32, h as u32, pixels)
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn icon(_app: &ugl_core::ClientApp, _size: i32) -> Option<image::RgbaImage> {
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Extracts the launcher icons installed on this PC into a temp folder.
    #[test]
    #[ignore = "depends on installed launchers"]
    fn extracts_installed_launcher_icons() {
        let dir = std::env::temp_dir().join("ugl-platform-icons");
        std::fs::create_dir_all(&dir).unwrap();
        let icons = extract_all(&crate::connectors(), &dir);
        for i in &icons {
            eprintln!("{} -> {}", i.platform, i.path.display());
        }
        assert!(!icons.is_empty());
    }

    #[test]
    fn extracts_an_exe_icon() {
        let exe = PathBuf::from(std::env::var("WINDIR").unwrap()).join("explorer.exe");
        let img = os::icon(&ClientApp::Exe(exe), 64).expect("explorer.exe has an icon");
        assert_eq!(img.dimensions(), (64, 64));
        assert!(img.pixels().any(|p| p[3] > 200), "has opaque pixels");
    }
}
