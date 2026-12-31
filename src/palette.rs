// Album-art colour extraction → seed hue/saturation for the dynamic scheme.

use crate::covers::Thumb;

/// Dominant expressive hue (degrees) and saturation (0..1) from a cover thumbnail.
pub fn seed_from_thumb(thumb: &Thumb) -> (f32, f32) {
    const BUCKETS: usize = 72; // 5° each
    let mut w = [0.0f32; BUCKETS];
    let mut s_sum = [0.0f32; BUCKETS];
    let mut x_sum = [0.0f32; BUCKETS];
    let mut y_sum = [0.0f32; BUCKETS];
    let mut neutral_w = 0.0f32;
    let mut neutral_sat = 0.0f32;

    let px = &thumb.rgba;
    let step = 3usize; // sample ~ every 3rd pixel in both axes → ~11k samples
    let mut y = 0;
    while y < thumb.h as usize {
        let mut x = 0;
        while x < thumb.w as usize {
            let i = (y * thumb.w as usize + x) * 4;
            let r = px[i] as f32 / 255.0;
            let g = px[i + 1] as f32 / 255.0;
            let b = px[i + 2] as f32 / 255.0;
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let v = max;
            let c = max - min;
            let s = if max > 0.0 { c / max } else { 0.0 };
            if v < 0.06 {
                x += step;
                continue;
            }
            let hue = if c < 1e-5 {
                0.0
            } else if max == r {
                60.0 * (((g - b) / c) % 6.0)
            } else if max == g {
                60.0 * ((b - r) / c + 2.0)
            } else {
                60.0 * ((r - g) / c + 4.0)
            }
            .rem_euclid(360.0);
            // Mid-bright, saturated pixels drive the seed; dark/washed ones barely count.
            let weight = (0.25 + 3.0 * v * (1.0 - v)) * (0.12 + s * s);
            if s < 0.14 || v < 0.12 {
                neutral_w += weight;
                neutral_sat += s * weight;
            } else {
                let bi = ((hue / 360.0 * BUCKETS as f32) as usize).min(BUCKETS - 1);
                let (sin_h, cos_h) = hue.to_radians().sin_cos();
                w[bi] += weight;
                s_sum[bi] += s * weight;
                x_sum[bi] += cos_h * weight;
                y_sum[bi] += sin_h * weight;
            }
            x += step;
        }
        y += step;
    }

    let colored_total: f32 = w.iter().sum();
    let total = colored_total + neutral_w;
    if total <= 0.0 || colored_total < total * 0.06 {
        // Essentially grayscale art → monochrome-ish scheme.
        return (220.0, 0.12);
    }

    // Pick the heaviest bucket, then merge neighbours (±1) for a stable hue.
    let mut best = 0usize;
    let mut best_w = -1.0f32;
    for (i, &wi) in w.iter().enumerate() {
        if wi > best_w {
            best_w = wi;
            best = i;
        }
    }
    let mut ww = 0.0;
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut ss = 0.0;
    for d in [-1isize, 0, 1] {
        let idx = ((best as isize + d).rem_euclid(BUCKETS as isize)) as usize;
        ww += w[idx];
        sx += x_sum[idx];
        sy += y_sum[idx];
        ss += s_sum[idx];
    }
    if ww <= 0.0 {
        return (220.0, 0.12);
    }
    let hue = sy.atan2(sx).to_degrees().rem_euclid(360.0);
    let sat = (ss / ww).clamp(0.0, 1.0);
    (hue, sat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(r: u8, g: u8, b: u8) -> Thumb {
        let mut rgba = Vec::with_capacity(64 * 64 * 4);
        for _ in 0..64 * 64 {
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        Thumb { w: 64, h: 64, rgba }
    }

    #[test]
    fn yellow_cover_yields_yellow_hue() {
        let (h, s) = seed_from_thumb(&solid(230, 200, 40));
        assert!((h - 51.0).abs() < 6.0, "hue {h}");
        assert!(s > 0.6, "sat {s}");
    }

    #[test]
    fn grey_cover_falls_back_to_monochrome() {
        let (_, s) = seed_from_thumb(&solid(120, 120, 120));
        assert!(s <= 0.2);
    }

    #[test]
    fn blue_cover_yields_blue_hue() {
        let (h, _) = seed_from_thumb(&solid(20, 110, 190));
        assert!((h - 208.0).abs() < 8.0, "hue {h}");
    }
}
