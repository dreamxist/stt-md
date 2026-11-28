//! The menubar glyph, cut out of the app icon at launch.

use tray_icon::Icon;

const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");
const TRAY_ICON_SIZE: u32 = 20;

pub fn build_idle_icon() -> Icon {
    to_icon(glyph_rgba())
}

/// The same glyph with a dot in the corner. Same size as the idle icon on
/// purpose: a wider item (it used to carry the timer as text) is the first
/// one macOS hides when the menubar runs out of room, and then there was no
/// way to stop the recording.
pub fn build_recording_icon() -> Icon {
    let mut rgba = glyph_rgba();
    stamp_dot(&mut rgba, TRAY_ICON_SIZE as usize);
    to_icon(rgba)
}

fn glyph_rgba() -> Vec<u8> {
    match glyph_rgba_from_png(APP_ICON_PNG, TRAY_ICON_SIZE) {
        Ok(rgba) => rgba,
        Err(e) => {
            eprintln!("[stt-md] failed to build tray icon from app icon: {e:?}");
            fallback_rgba()
        }
    }
}

fn to_icon(rgba: Vec<u8>) -> Icon {
    Icon::from_rgba(rgba, TRAY_ICON_SIZE, TRAY_ICON_SIZE).expect("valid RGBA buffer")
}

/// A solid dot in the bottom-right corner, cut out of the glyph with a
/// transparent ring so it reads as a separate mark.
fn stamp_dot(rgba: &mut [u8], size: usize) {
    let (cx, cy) = (size as f32 - 4.5, size as f32 - 4.5);
    let (dot, ring) = (3.6_f32, 5.2_f32);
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

/// Extracts the light glyph (waveform + text lines) from the app icon and
/// turns it into a monochrome template image: luminance → alpha, so the dark
/// tile background disappears and macOS tints it for light/dark menubars.
fn glyph_rgba_from_png(png_bytes: &[u8], size: u32) -> anyhow::Result<Vec<u8>> {
    let decoder = png::Decoder::new(png_bytes);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    let (w, h) = (info.width as usize, info.height as usize);
    let bpp = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        other => anyhow::bail!("unsupported app-icon color type: {other:?}"),
    };
    anyhow::ensure!(info.bit_depth == png::BitDepth::Eight, "expected 8-bit png");

    // Per-source-pixel glyph alpha, then area-average downscale for smooth edges.
    let glyph_alpha = |x: usize, y: usize| -> f32 {
        let p = (y * w + x) * bpp;
        let (r, g, b) = (buf[p] as f32, buf[p + 1] as f32, buf[p + 2] as f32);
        let a = if bpp == 4 { buf[p + 3] as f32 / 255.0 } else { 1.0 };
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        // Tile background is dark navy (lum ≈ 20-40); glyph is near-white.
        (((lum - 60.0) / 80.0).clamp(0.0, 1.0)) * a
    };

    // Crop to the glyph's (square, centered) bounding box: the tile has a lot
    // of padding and the glyph would come out tiny at menubar size.
    let (mut bx0, mut bx1, mut by0, mut by1) = (w, 0usize, h, 0usize);
    for y in 0..h {
        for x in 0..w {
            if glyph_alpha(x, y) > 0.5 {
                bx0 = bx0.min(x);
                bx1 = bx1.max(x);
                by0 = by0.min(y);
                by1 = by1.max(y);
            }
        }
    }
    anyhow::ensure!(bx0 <= bx1 && by0 <= by1, "no glyph pixels found in app icon");
    let side = (bx1 - bx0 + 1).max(by1 - by0 + 1);
    let cx = (bx0 + bx1) / 2;
    let cy = (by0 + by1) / 2;
    let ox0 = cx.saturating_sub(side / 2) as isize;
    let oy0 = cy.saturating_sub(side / 2) as isize;

    let out_px = size as usize;
    let mut rgba = vec![0u8; out_px * out_px * 4];
    for oy in 0..out_px {
        let (y0, y1) = (oy * side / out_px, ((oy + 1) * side / out_px).max(oy * side / out_px + 1));
        for ox in 0..out_px {
            let (x0, x1) = (ox * side / out_px, ((ox + 1) * side / out_px).max(ox * side / out_px + 1));
            let mut acc = 0.0;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let (ix, iy) = (ox0 + sx as isize, oy0 + sy as isize);
                    if ix >= 0 && (ix as usize) < w && iy >= 0 && (iy as usize) < h {
                        acc += glyph_alpha(ix as usize, iy as usize);
                    }
                }
            }
            let avg = acc / ((y1 - y0) * (x1 - x0)) as f32;
            let idx = (oy * out_px + ox) * 4;
            rgba[idx + 3] = (avg * 255.0).round() as u8;
        }
    }
    Ok(rgba)
}

fn fallback_rgba() -> Vec<u8> {
    // 20x20. "STT" en pixel art (5x7 por letra, separador 1px).
    let pattern: [&str; 20] = [
        "....................",
        "....................",
        "....................",
        "....................",
        "....................",
        "....................",
        "..####.#####.#####..",
        ".#........#.....#...",
        ".#........#.....#...",
        "..###.....#.....#...",
        ".....#....#.....#...",
        ".....#....#.....#...",
        ".####.....#.....#...",
        "....................",
        "....................",
        "....................",
        "....................",
        "....................",
        "....................",
        "....................",
    ];
    rgba_from_pattern(&pattern)
}

fn rgba_from_pattern(pattern: &[&str]) -> Vec<u8> {
    let size = pattern.len() as u32;
    debug_assert!(pattern.iter().all(|r| r.chars().count() == size as usize));
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for (y, row) in pattern.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            if ch == '#' {
                let idx = ((y as u32 * size + x as u32) * 4) as usize;
                rgba[idx + 3] = 255;
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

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
