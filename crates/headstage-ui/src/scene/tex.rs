//! Unpacks the small picture format of the files in `textures/`, and makes the hole pattern.

/// Width, height and RGBA bytes.
pub struct Picture {
    pub size: [i32; 2],
    pub rgba: Vec<u8>,
}

/// One plane of 4x4 blocks: two end values, then sixteen 3-bit steps between them.
fn plane(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for (i, b) in data.chunks_exact(8).take(w * h / 16).enumerate() {
        let (bx, by) = (i % (w / 4) * 4, i / (w / 4) * 4);
        let (lo, hi) = (b[0] as u32, b[1] as u32);
        let step = [0, 1, 2, 3, 4, 5, 6, 7].map(|k| ((lo * (7 - k) + hi * k + 3) / 7) as u8);
        let mut bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
        for y in 0..4 {
            let row = &mut out[(by + y) * w + bx..][..4];
            for v in row {
                *v = step[(bits & 7) as usize];
                bits >>= 3;
            }
        }
    }
    out
}

pub fn unpack(data: &[u8]) -> Result<Picture, String> {
    let word = |i: usize| {
        data.get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let (Some(w), Some(h)) = (word(4), word(8)) else {
        return Err("texture file is cut short".into());
    };
    let (full, half) = (w * h / 2, w * h / 8);
    if &data[..4] != b"SEV1" || data.len() != 12 + full + 2 * half {
        return Err("texture file is damaged".into());
    }
    let y = plane(&data[12..], w, h);
    let co = plane(&data[12 + full..], w / 2, h / 2);
    let cg = plane(&data[12 + full + half..], w / 2, h / 2);
    // Colour is stored at half size; widen it smoothly so edges do not turn blocky.
    let soft = |p: &[u8], x: usize, y: usize| -> i32 {
        let (cw, ch) = (w / 2, h / 2);
        let (x0, y0) = (x / 2, y / 2);
        let x1 = if x % 2 == 0 {
            x0.saturating_sub(1)
        } else {
            (x0 + 1).min(cw - 1)
        };
        let y1 = if y % 2 == 0 {
            y0.saturating_sub(1)
        } else {
            (y0 + 1).min(ch - 1)
        };
        let g = |a: usize, b: usize| p[b * cw + a] as i32;
        (9 * g(x0, y0) + 3 * g(x1, y0) + 3 * g(x0, y1) + g(x1, y1) + 8) / 16 - 128
    };
    let mut rgba = vec![255u8; w * h * 4];
    for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
        let (x, yy) = (i % w, i / w);
        let (l, o, g) = (y[i] as i32, soft(&co, x, yy), soft(&cg, x, yy));
        let t = l - g;
        px[0] = (t + o).clamp(0, 255) as u8;
        px[1] = (l + g).clamp(0, 255) as u8;
        px[2] = (t - o).clamp(0, 255) as u8;
    }
    Ok(Picture {
        size: [w as i32, h as i32],
        rgba,
    })
}

/// Holes per side of the repeating tile, and its size in pixels.
pub const HOLES: usize = 8;
const TILE: usize = 256;

/// Drilled panel: 255 is the full surface colour. The lower rim of each hole catches some light.
pub fn holes() -> ([i32; 2], Vec<u8>) {
    let cell = (TILE / HOLES) as f32;
    let px = (0..TILE * TILE)
        .map(|i| {
            let (x, y) = ((i % TILE) as f32 + 0.5, (i / TILE) as f32 + 0.5);
            let (dx, dy) = (x % cell / cell - 0.5, y % cell / cell - 0.5);
            let r = (dx * dx + dy * dy).sqrt();
            let edge = ((r - 0.33) * cell + 0.5).clamp(0.0, 1.0);
            let inside = 0.05 + 0.22 * ((-dy - 0.08) / 0.2).clamp(0.0, 1.0);
            ((inside + (1.0 - inside) * edge) * 255.0) as u8
        })
        .collect();
    ([TILE as i32; 2], px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_picture_unpacks() {
        for (d, size) in [
            (&include_bytes!("../../textures/desk.tex")[..], [1440, 456]),
            (&include_bytes!("../../textures/hall.tex")[..], [704, 312]),
            (&include_bytes!("../../textures/wood.tex")[..], [512, 512]),
        ] {
            let p = unpack(d).unwrap();
            assert_eq!(p.size, size);
            assert!(p.rgba.iter().step_by(4).any(|v| *v > 40));
        }
        assert!(unpack(b"SEV1").is_err());
    }
}
