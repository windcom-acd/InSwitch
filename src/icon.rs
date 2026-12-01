//! The app icon (assets/icon.svg): a rounded key with swap arrows,
//! pre-rendered at the sizes Windows uses. The tray version adds a dot in the corner coloured by connection state.

const ICONS: &[(u32, &[u8])] = &[
    (16, include_bytes!("../assets/icon-16.png")),
    (20, include_bytes!("../assets/icon-20.png")),
    (24, include_bytes!("../assets/icon-24.png")),
    (32, include_bytes!("../assets/icon-32.png")),
    (48, include_bytes!("../assets/icon-48.png")),
    (64, include_bytes!("../assets/icon-64.png")),
    (256, include_bytes!("../assets/icon-256.png")),
];

/// The icon as `size`×`size` RGBA (straight alpha).
pub fn render_brand(size: u32) -> Vec<u8> {
    let (src_size, bytes) = ICONS
        .iter()
        .find(|(s, _)| *s >= size)
        .copied()
        .unwrap_or(ICONS[ICONS.len() - 1]);
    let src = decode_rgba(bytes, src_size);
    if src_size == size {
        return src;
    }
    // Area-average down to the requested size, weighting colour by alpha.
    let mut out = vec![0u8; (size * size * 4) as usize];
    let scale = src_size as f32 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let x0 = (x as f32 * scale) as u32;
            let x1 = (((x + 1) as f32 * scale).ceil() as u32).min(src_size);
            let y0 = (y as f32 * scale) as u32;
            let y1 = (((y + 1) as f32 * scale).ceil() as u32).min(src_size);
            let (mut rgb, mut alpha, mut n) = ([0f32; 3], 0f32, 0f32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = ((sy * src_size + sx) * 4) as usize;
                    let a = src[i + 3] as f32;
                    for c in 0..3 {
                        rgb[c] += src[i + c] as f32 * a;
                    }
                    alpha += a;
                    n += 1.0;
                }
            }
            let i = ((y * size + x) * 4) as usize;
            if alpha > 0.0 {
                for c in 0..3 {
                    out[i + c] = (rgb[c] / alpha).round() as u8;
                }
            }
            out[i + 3] = (alpha / n.max(1.0)).round() as u8;
        }
    }
    out
}

fn decode_rgba(bytes: &[u8], size: u32) -> Vec<u8> {
    let fallback = || vec![0u8; (size * size * 4) as usize];
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let Ok(mut reader) = decoder.read_info() else {
        return fallback();
    };
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let Ok(info) = reader.next_frame(&mut buf) else {
        return fallback();
    };
    let data = &buf[..info.buffer_size()];
    let out: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        _ => return fallback(),
    };
    if out.len() == (size * size * 4) as usize {
        out
    } else {
        fallback()
    }
}

/// The icon with a status dot of `color` in the bottom-right corner, for
/// the tray.
pub fn render(size: u32, color: [u8; 3]) -> Vec<u8> {
    let mut out = render_brand(size);
    let s = size as f32;
    let r = s * 0.19;
    let (cx, cy) = (s - r - 0.5, s - r - 0.5);
    // A transparent ring around the dot keeps it apart from the icon.
    let ring = r + s * 0.07;
    const SS: u32 = 4;
    for py in 0..size {
        for px in 0..size {
            let (mut dot, mut gap) = (0f32, 0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
                    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
                    if d <= r {
                        dot += 1.0;
                    } else if d <= ring {
                        gap += 1.0;
                    }
                }
            }
            let n = (SS * SS) as f32;
            let (dot, gap) = (dot / n, gap / n);
            if dot == 0.0 && gap == 0.0 {
                continue;
            }
            let i = ((py * size + px) * 4) as usize;
            let under = out[i + 3] as f32 / 255.0 * (1.0 - dot - gap);
            let alpha = dot + under;
            if alpha <= 0.0 {
                out[i + 3] = 0;
                continue;
            }
            for c in 0..3 {
                out[i + c] =
                    ((color[c] as f32 * dot + out[i + c] as f32 * under) / alpha).round() as u8;
            }
            out[i + 3] = (alpha * 255.0).round() as u8;
        }
    }
    out
}

pub const BLUE: [u8; 3] = [0, 120, 215];
pub const GREEN: [u8; 3] = [22, 198, 12];
pub const GREY: [u8; 3] = [150, 150, 150];
pub const AMBER: [u8; 3] = [255, 160, 0];

#[cfg(test)]
mod tests {
    #[test]
    fn icon_has_artwork_and_clear_corner() {
        for size in [16, 32, 40, 64] {
            let px = super::render_brand(size);
            assert_eq!(px.len(), (size * size * 4) as usize);
            assert_eq!(px[3], 0, "top-left corner must be transparent");
            assert!(px.chunks_exact(4).any(|p| p[3] > 200), "artwork must be drawn");
        }
        let tray = super::render(32, super::GREEN);
        let corner = ((28 * 32 + 28) * 4) as usize;
        assert_eq!(&tray[corner..corner + 4], &[22, 198, 12, 255], "status dot");
    }
}
