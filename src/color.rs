/// `#8AB4FF`: used without a cover, and for grey / black-and-white covers.
const DEFAULT_ACCENT: [f32; 3] = [0x8A as f32 / 255.0, 0xB4 as f32 / 255.0, 0xFF as f32 / 255.0];
/// Covers whose mean pixel saturation is below this count as grey.
const MIN_SATURATION: f32 = 0.08;
/// Pixels with less chroma than this (max - min, 0..255) count as grey, so
/// compression noise in dark areas doesn't read as colour.
const MIN_CHROMA: u8 = 4;

/// Average BGRA pixels, then normalise to a readable accent color (RGB, 0..1).
/// Grey covers (mean saturation < 0.08) get the default accent: they have
/// no hue to keep, and boosting their saturation would turn them red.
pub fn accent_from_bgra(px: &[u8], w: u32, h: u32) -> [f32; 3] {
    let n = (w as usize) * (h as usize);
    let n = n.min(px.len() / 4);
    if n == 0 {
        return DEFAULT_ACCENT;
    }
    let (mut b, mut g, mut r) = (0u64, 0u64, 0u64);
    let mut sat = 0.0f32;
    for p in px.chunks_exact(4).take(n) {
        b += p[0] as u64;
        g += p[1] as u64;
        r += p[2] as u64;
        let (max, min) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        if max - min >= MIN_CHROMA {
            sat += rgb_to_hsl(p[2] as f32 / 255.0, p[1] as f32 / 255.0, p[0] as f32 / 255.0).1;
        }
    }
    let d = n as f32 * 255.0;
    let (h, s, l) = rgb_to_hsl(r as f32 / d, g as f32 / d, b as f32 / d);
    if sat / (n as f32) < MIN_SATURATION || s <= f32::EPSILON {
        return DEFAULT_ACCENT;
    }
    hsl_to_rgb(h, s.max(0.35), l.clamp(0.55, 0.75))
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lightness(c: [f32; 3]) -> f32 {
        (c[0].max(c[1]).max(c[2]) + c[0].min(c[1]).min(c[2])) / 2.0
    }

    const DEFAULT: [f32; 3] = DEFAULT_ACCENT;

    fn hue(c: [f32; 3]) -> f32 {
        rgb_to_hsl(c[0], c[1], c[2]).0
    }

    #[test]
    fn accent_dark_input_brightened() {
        // A dark navy cover (BGRA): brightened, still blue.
        let px = vec![60u8, 20, 10, 255].repeat(4);
        let c = accent_from_bgra(&px, 2, 2);
        assert!(lightness(c) >= 0.55 - 1e-4, "{c:?}");
        assert!((hue(c) - 228.0).abs() < 3.0, "{c:?}");
    }

    #[test]
    fn accent_keeps_hue_of_colored_input() {
        // Orange-red (r=200, g=80, b=40).
        let px = vec![40u8, 80, 200, 255].repeat(9);
        let c = accent_from_bgra(&px, 3, 3);
        assert!((hue(c) - 15.0).abs() < 2.0, "{c:?}");
        assert!(c[0] > c[1] && c[1] > c[2], "{c:?}");
    }

    #[test]
    fn grey_white_and_black_covers_use_default() {
        for v in [0u8, 128, 255] {
            let px = vec![v, v, v, 255].repeat(4);
            assert_eq!(accent_from_bgra(&px, 2, 2), DEFAULT, "level {v}");
        }
        // A black-and-white photo with slight noise is still "grey".
        let px: Vec<u8> = (0..64u32)
            .flat_map(|i| {
                let v = (i * 4) as u8;
                [v, v.saturating_add((i % 2) as u8), v, 255]
            })
            .collect();
        assert_eq!(accent_from_bgra(&px, 8, 8), DEFAULT);
    }

    #[test]
    fn accent_empty_default() {
        let c = accent_from_bgra(&[], 0, 0);
        assert_eq!(c, [0x8A as f32 / 255.0, 0xB4 as f32 / 255.0, 0xFF as f32 / 255.0]);
        assert_eq!(accent_from_bgra(&[1, 2, 3, 4], 0, 5), c);
    }
}
