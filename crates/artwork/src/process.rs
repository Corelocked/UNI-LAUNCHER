use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use std::path::Path;
use ugl_core::ArtKind;

/// Largest width kept per slot.
/// * Covers: 600 px matches Steam's 600×900 native library capsule and stays razor-sharp on HiDPI displays.
/// * Heroes: up to 3200 px for full-bleed 1440p/4K Home backdrops.
/// * Logos: up to 1280 px for crisp transparent title art on HiDPI Home screens.
///
/// The recommended upload sizes in the UI (`app/src/artSpec.ts`) follow these.
fn max_width(kind: ArtKind) -> u32 {
    match kind {
        ArtKind::Cover => 600,
        ArtKind::Hero => 3200,
        ArtKind::Logo => 1280,
    }
}

/// Grid tiles show heroes ~260–440 css px wide; 1280 px keeps them crisp at 2×–3× DPI
/// without decoding full 3200 px backdrops for every tile.
const HERO_THUMB_WIDTH: u32 = 1280;

/// `12-hero.webp` -> `12-hero.thumb.webp`.
pub fn thumb_path(out: &Path) -> std::path::PathBuf {
    out.with_extension("thumb.webp")
}

fn quality(kind: ArtKind) -> f32 {
    match kind {
        ArtKind::Logo => 92.0,
        ArtKind::Cover | ArtKind::Hero => 88.0,
    }
}

/// Decode, downscale and write a high-quality WebP. Writes to a temp file and renames
/// so the UI never sees a half-written image.
pub fn encode_to(bytes: &[u8], kind: ArtKind, out: &Path) -> Result<(), String> {
    let img = decode(bytes).map_err(|e| format!("decode: {e}"))?;
    let img = if kind == ArtKind::Hero && is_icon(&img) { banner_from_icon(&img) } else { img };
    write_slot(img, kind, out)
}

/// The FTB App stores pack logos as one image-type byte (0-3) followed by the
/// image file.
fn decode(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    image::load_from_memory(bytes).or_else(|e| match bytes {
        [0..=3, rest @ ..] => image::load_from_memory(rest).map_err(|_| e),
        _ => Err(e),
    })
}

/// Small and roughly square, like a modpack icon: too little to fill a banner.
fn is_icon(img: &DynamicImage) -> bool {
    let (w, h) = img.dimensions();
    w.max(h) <= 512 && w * 4 <= h * 5
}

/// The icon at a readable size, centered over a dimmed blur of itself.
fn banner_from_icon(icon: &DynamicImage) -> DynamicImage {
    const SIZE: (u32, u32) = (1280, 600);
    const ICON: u32 = 360;
    // Blurring a tiny copy and scaling it up is cheap and just as smooth.
    let mut banner = DynamicImage::ImageRgb8(icon.to_rgb8())
        .resize_to_fill(64, 30, FilterType::Triangle)
        .blur(3.0)
        .resize_exact(SIZE.0, SIZE.1, FilterType::CatmullRom)
        .brighten(-25)
        .to_rgba8();
    let front = icon.resize(ICON, ICON, FilterType::Lanczos3).to_rgba8();
    let (x, y) = ((SIZE.0 - front.width()) / 2, (SIZE.1 - front.height()) / 2);
    image::imageops::overlay(&mut banner, &front, x.into(), y.into());
    DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(banner).to_rgb8())
}

/// Downscale for the slot and write it (plus the tile thumbnail for heroes).
fn write_slot(img: DynamicImage, kind: ArtKind, out: &Path) -> Result<(), String> {
    let img = downscale(img, max_width(kind));
    if kind == ArtKind::Hero {
        // Written first: the UI falls back to the full image while it is missing.
        write_webp(&downscale(img.clone(), HERO_THUMB_WIDTH), kind, &thumb_path(out))?;
    }
    write_webp(&img, kind, out)
}

/// Largest image file accepted as custom artwork.
pub const MAX_CUSTOM_BYTES: usize = 40 * 1024 * 1024;

/// Process a user-picked image like fetched art (same sizes, same thumbnail).
/// Returns the picked image's original size, for "too small" hints.
pub fn encode_custom(bytes: &[u8], kind: ArtKind, out: &Path) -> Result<(u32, u32), String> {
    if bytes.len() > MAX_CUSTOM_BYTES {
        return Err(format!("image is larger than {} MB", MAX_CUSTOM_BYTES / (1024 * 1024)));
    }
    let img = image::load_from_memory(bytes).map_err(|e| format!("not a supported image (PNG, JPEG or WebP): {e}"))?;
    let size = img.dimensions();
    if size.0 < 16 || size.1 < 16 {
        return Err("image is too small".into());
    }
    write_slot(img, kind, out)?;
    Ok(size)
}

fn write_webp(img: &DynamicImage, kind: ArtKind, out: &Path) -> Result<(), String> {
    let (w, h) = img.dimensions();
    let q = quality(kind);
    let encoded = if kind == ArtKind::Logo || img.color().has_alpha() {
        let rgba = img.to_rgba8();
        webp::Encoder::from_rgba(&rgba, w, h).encode(q).to_vec()
    } else {
        let rgb = img.to_rgb8();
        webp::Encoder::from_rgb(&rgb, w, h).encode(q).to_vec()
    };
    let tmp = out.with_extension("tmp");
    std::fs::write(&tmp, &encoded).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, out).map_err(|e| format!("rename {}: {e}", out.display()))
}

/// Re-encode a user-picked theme background: at most 2560 px wide, crisp WebP.
pub fn encode_background(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("not a supported image: {e}"))?;
    let img = downscale(img, 2560);
    let (w, h) = img.dimensions();
    let rgb = img.to_rgb8();
    Ok(webp::Encoder::from_rgb(&rgb, w, h).encode(84.0).to_vec())
}

fn downscale(img: DynamicImage, max_w: u32) -> DynamicImage {
    let (w, h) = img.dimensions();
    if w <= max_w {
        return img;
    }
    let new_h = ((h as f64) * (max_w as f64) / (w as f64)).round().max(1.0) as u32;
    img.resize_exact(max_w, new_h, FilterType::Lanczos3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_downscales() {
        let img = DynamicImage::new_rgb8(1200, 1800);
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = std::env::temp_dir().join(format!("ugl-art-test-{}.webp", std::process::id()));
        encode_to(&png, ArtKind::Cover, &out).unwrap();
        let decoded = image::open(&out).unwrap();
        std::fs::remove_file(&out).ok();
        assert_eq!(decoded.dimensions(), (600, 900));
    }

    #[test]
    fn heroes_get_a_thumbnail() {
        let img = DynamicImage::new_rgb8(3840, 1240);
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = std::env::temp_dir().join(format!("ugl-hero-test-{}.webp", std::process::id()));
        encode_to(&png, ArtKind::Hero, &out).unwrap();
        let full = image::open(&out).unwrap().dimensions();
        let thumb = image::open(thumb_path(&out)).unwrap().dimensions();
        std::fs::remove_file(&out).ok();
        std::fs::remove_file(thumb_path(&out)).ok();
        assert_eq!(full, (3200, 1033));
        assert_eq!(thumb, (1280, 413));
    }

    #[test]
    fn gif_icons_become_banners() {
        let mut gif = Vec::new();
        DynamicImage::new_rgba8(256, 256)
            .write_to(&mut std::io::Cursor::new(&mut gif), image::ImageFormat::Gif)
            .unwrap();
        let out = std::env::temp_dir().join(format!("ugl-icon-test-{}.webp", std::process::id()));
        encode_to(&gif, ArtKind::Hero, &out).unwrap();
        let banner = image::open(&out).unwrap().dimensions();
        encode_to(&gif, ArtKind::Cover, &out).unwrap();
        let cover = image::open(&out).unwrap().dimensions();
        std::fs::remove_file(&out).ok();
        std::fs::remove_file(thumb_path(&out)).ok();
        assert_eq!(banner, (1280, 600));
        assert_eq!(cover, (256, 256), "covers keep the icon as is");
    }

    /// `UGL_ICON=<image> UGL_OUT=<folder> cargo test -p ugl-artwork preview_icon -- --ignored`
    #[test]
    #[ignore = "writes previews of a real image"]
    fn preview_icon() {
        let bytes = std::fs::read(std::env::var("UGL_ICON").unwrap()).unwrap();
        let out = std::path::PathBuf::from(std::env::var("UGL_OUT").unwrap());
        encode_to(&bytes, ArtKind::Hero, &out.join("hero.webp")).unwrap();
        encode_to(&bytes, ArtKind::Cover, &out.join("cover.webp")).unwrap();
    }

    #[test]
    fn decodes_ftb_logos() {
        for (kind, format) in [(0u8, image::ImageFormat::Png), (1, image::ImageFormat::Jpeg)] {
            let mut logo = vec![kind];
            let mut file = Vec::new();
            DynamicImage::new_rgb8(64, 64).write_to(&mut std::io::Cursor::new(&mut file), format).unwrap();
            logo.extend(file);
            assert_eq!(decode(&logo).unwrap().dimensions(), (64, 64));
        }
    }

    #[test]
    fn custom_art_reports_the_picked_size() {
        let img = DynamicImage::new_rgba8(1600, 480);
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = std::env::temp_dir().join(format!("ugl-custom-test-{}.webp", std::process::id()));
        let size = encode_custom(&png, ArtKind::Logo, &out).unwrap();
        let stored = image::open(&out).unwrap().dimensions();
        std::fs::remove_file(&out).ok();
        assert_eq!(size, (1600, 480));
        assert_eq!(stored, (1280, 384));
        assert!(encode_custom(b"nope", ArtKind::Cover, &out).is_err());
    }

    #[test]
    fn rejects_garbage() {
        let out = std::env::temp_dir().join("ugl-never-written.webp");
        assert!(encode_to(b"not an image", ArtKind::Hero, &out).is_err());
        assert!(!out.exists());
    }
}
