//! The menubar glyph: `assets/tray.png`, drawn from `assets/tray.svg`.
//!
//! On Windows the tray has no template images, and a dark glyph disappears
//! on the dark taskbar, so it shows the app icon in colour
//! (`assets/tray-win.png`, the icon at 32 px) with a red dot while recording.

use tray_icon::{Icon, TrayIcon};

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const TRAY_PNG: &[u8] = include_bytes!("../../assets/tray.png");
/// Pixels per side. The menubar draws the image 18 pt tall, so 36 px is sharp
/// on a Retina screen instead of an upscaled 20 px blur.
const TRAY_ICON_SIZE: u32 = 36;

#[cfg(not(target_os = "macos"))]
const TRAY_WIN_PNG: &[u8] = include_bytes!("../../assets/tray-win.png");
#[cfg(not(target_os = "macos"))]
const TRAY_WIN_SIZE: u32 = 32;

pub fn build_idle_icon() -> Icon {
    #[cfg(target_os = "macos")]
    return to_icon(glyph_rgba());
    #[cfg(not(target_os = "macos"))]
    return colour_icon(false);
}

/// Puts the idle or the recording icon in the tray.
pub fn show(tray: &TrayIcon, recording: bool) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let icon = if recording { build_recording_icon() } else { build_idle_icon() };
        tray.set_icon_with_as_template(Some(icon), true)?;
    }
    #[cfg(not(target_os = "macos"))]
    tray.set_icon(Some(colour_icon(recording)))?;
    Ok(())
}

/// The app icon as it is, with a red dot in the corner while recording.
#[cfg(not(target_os = "macos"))]
fn colour_icon(recording: bool) -> Icon {
    let size = TRAY_WIN_SIZE;
    let mut rgba = match rgba_from_png(TRAY_WIN_PNG, size) {
        Ok(rgba) => rgba,
        Err(e) => {
            eprintln!("[stt-md] failed to load the tray icon: {e:?}");
            let mut ring = fallback_rgba();
            ring.chunks_exact_mut(4).for_each(|px| px[..3].fill(0x7C));
            return to_icon(ring);
        }
    };
    if recording {
        stamp_red_dot(&mut rgba, size as usize);
    }
    Icon::from_rgba(rgba, size, size).expect("valid RGBA buffer")
}

#[cfg(not(target_os = "macos"))]
fn rgba_from_png(png_bytes: &[u8], size: u32) -> anyhow::Result<Vec<u8>> {
    let decoder = png::Decoder::new(png_bytes);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    anyhow::ensure!(info.width == size && info.height == size, "tray icon is {}x{}", info.width, info.height);
    anyhow::ensure!(info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight, "expected 8-bit RGBA");
    buf.truncate((size * size * 4) as usize);
    Ok(buf)
}

/// Same place and size as the macOS dot, in red, with a white ring so it
/// reads on any colour of taskbar.
#[cfg(not(target_os = "macos"))]
fn stamp_red_dot(rgba: &mut [u8], size: usize) {
    let scale = size as f32 / 20.0;
    let (cx, cy) = (size as f32 - 4.5 * scale, size as f32 - 4.5 * scale);
    let (dot, ring) = (3.6 * scale, 5.0 * scale);
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let px = &mut rgba[(y * size + x) * 4..][..4];
            if d <= dot {
                px.copy_from_slice(&[0xE5, 0x2B, 0x2B, 0xFF]);
            } else if d <= ring {
                px.copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
            }
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// The same glyph with a dot in the corner. Same size as the idle icon on
/// purpose: a wider item (it used to carry the timer as text) is the first
/// one macOS hides when the menubar runs out of room, and then there was no
/// way to stop the recording.
pub fn build_recording_icon() -> Icon {
    let mut rgba = glyph_rgba();
    stamp_dot(&mut rgba, TRAY_ICON_SIZE as usize);
    to_icon(rgba)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn glyph_rgba() -> Vec<u8> {
    match template_rgba_from_png(TRAY_PNG, TRAY_ICON_SIZE) {
        Ok(rgba) => rgba,
        Err(e) => {
            eprintln!("[stt-md] failed to load the tray glyph: {e:?}");
            fallback_rgba()
        }
    }
}

fn to_icon(rgba: Vec<u8>) -> Icon {
    Icon::from_rgba(rgba, TRAY_ICON_SIZE, TRAY_ICON_SIZE).expect("valid RGBA buffer")
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// A solid dot in the bottom-right corner, cut out of the glyph with a
/// transparent ring so it reads as a separate mark.
fn stamp_dot(rgba: &mut [u8], size: usize) {
    let scale = size as f32 / 20.0;
    let (cx, cy) = (size as f32 - 4.5 * scale, size as f32 - 4.5 * scale);
    let (dot, ring) = (3.6 * scale, 5.2 * scale);
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let alpha = &mut rgba[(y * size + x) * 4 + 3];
            if d <= dot {
                *alpha = 255;
            } else if d <= ring {
                *alpha = 0;
            }
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// Reads the menubar glyph (dark ink on transparent) as a template image:
/// only the alpha matters, macOS paints it for light and dark menubars.
fn template_rgba_from_png(png_bytes: &[u8], size: u32) -> anyhow::Result<Vec<u8>> {
    let decoder = png::Decoder::new(png_bytes);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    anyhow::ensure!(
        info.width == size && info.height == size,
        "tray glyph is {}x{}, expected {size}x{size}",
        info.width,
        info.height
    );
    anyhow::ensure!(info.color_type == png::ColorType::Rgba, "tray glyph must be RGBA");
    anyhow::ensure!(info.bit_depth == png::BitDepth::Eight, "expected 8-bit png");
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for (out, px) in rgba.chunks_exact_mut(4).zip(buf.chunks_exact(4)) {
        let lum = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
        let ink = 1.0 - lum / 255.0;
        out[3] = (ink * px[3] as f32).round() as u8;
    }
    Ok(rgba)
}

fn fallback_rgba() -> Vec<u8> {
    // A ring, so the item is still there to click if the glyph fails to load.
    let size = TRAY_ICON_SIZE as usize;
    let c = size as f32 / 2.0;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            if (d - (c - 2.5)).abs() <= 1.2 {
                rgba[(y * size + x) * 4 + 3] = 255;
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn the_colour_icon_loads_and_marks_recording() {
        let idle = rgba_from_png(TRAY_WIN_PNG, TRAY_WIN_SIZE).expect("tray-win.png loads");
        let mut rec = idle.clone();
        stamp_red_dot(&mut rec, TRAY_WIN_SIZE as usize);
        assert_ne!(idle, rec);
        assert_eq!(rec.len(), (TRAY_WIN_SIZE * TRAY_WIN_SIZE * 4) as usize);
    }

    #[test]
    fn the_glyph_loads_and_has_ink() {
        let rgba = template_rgba_from_png(TRAY_PNG, TRAY_ICON_SIZE).expect("tray.png loads");
        let inked = rgba.chunks_exact(4).filter(|p| p[3] > 128).count();
        assert!(inked > 50, "only {inked} inked pixels");
    }

    #[test]
    fn the_recording_dot_marks_only_the_corner() {
        let size = TRAY_ICON_SIZE as usize;
        let idle = glyph_rgba();
        let mut rec = idle.clone();
        stamp_dot(&mut rec, size);
        let alpha = |buf: &[u8], x: usize, y: usize| buf[(y * size + x) * 4 + 3];
        assert_eq!(alpha(&rec, size - 5, size - 5), 255);
        for (x, y) in [(2, 2), (size / 2, 2), (2, size / 2)] {
            assert_eq!(alpha(&rec, x, y), alpha(&idle, x, y));
        }
        assert_eq!(rec.len(), size * size * 4);
    }
}
