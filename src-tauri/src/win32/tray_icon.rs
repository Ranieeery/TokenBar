pub const TRAY_ICON_SIZE: usize = 32;

fn color_for_percent(pct: Option<f64>) -> [u8; 3] {
    match pct {
        None => [96, 96, 108],         // muted gray
        Some(v) if v <= 20.0 => [248, 113, 113], // red #F87171
        Some(v) if v <= 45.0 => [251, 191, 36],  // amber #FBBF24
        Some(_) => [52, 211, 153],     // green #34D399
    }
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let dx = (px - cx).abs() - hw + r;
    let dy = (py - cy).abs() - hh + r;
    let out = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let inside = dx.max(dy).min(0.0);
    out + inside - r
}

fn blend(buf: &mut [u8], idx: usize, rgb: [u8; 3], alpha: f32) {
    let a = clamp01(alpha);
    if a <= 0.0 {
        return;
    }
    let dst_a = buf[idx + 3] as f32 / 255.0;
    let out_a = a + dst_a * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    buf[idx] = ((rgb[0] as f32 * a + buf[idx] as f32 * dst_a * (1.0 - a)) / out_a).round() as u8;
    buf[idx + 1] =
        ((rgb[1] as f32 * a + buf[idx + 1] as f32 * dst_a * (1.0 - a)) / out_a).round() as u8;
    buf[idx + 2] =
        ((rgb[2] as f32 * a + buf[idx + 2] as f32 * dst_a * (1.0 - a)) / out_a).round() as u8;
    buf[idx + 3] = (out_a * 255.0).round() as u8;
}

pub fn render_tray_icon(cld: Option<f64>, cdx: Option<f64>, agy: Option<f64>) -> Vec<u8> {
    let s = TRAY_ICON_SIZE;
    let sf = s as f32;
    let mut rgba = vec![0u8; s * s * 4];

    let bg = [24u8, 24, 28]; // #18181C
    let border = [76u8, 76, 88];
    let track = [46u8, 46, 54];

    let bar_w = 5.0_f32;
    let bar_h = 20.0_f32;
    let bar_top = (sf - bar_h) * 0.5;
    let bar_r = 1.6_f32;

    let bars = [
        (9.0_f32, cld),
        (16.0_f32, cdx),
        (23.0_f32, agy),
    ];

    for y in 0..s {
        for x in 0..s {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let idx = (y * s + x) * 4;

            let d = sd_rounded_box(px, py, sf * 0.5, sf * 0.5, 14.5, 14.5, 6.0);
            let mask = clamp01(0.5 - d);
            if mask <= 0.0 {
                continue;
            }

            blend(&mut rgba, idx, bg, mask);

            let border_alpha = clamp01(0.5 - (d + 0.6).abs() + 0.6);
            if border_alpha > 0.0 && d <= 0.5 {
                blend(&mut rgba, idx, border, border_alpha * mask * 0.78);
            }

            for (cx, pct) in bars {
                let td = sd_rounded_box(px, py, cx, bar_top + bar_h * 0.5, bar_w * 0.5, bar_h * 0.5, bar_r);
                let t_mask = clamp01(0.5 - td);
                if t_mask <= 0.0 {
                    continue;
                }
                blend(&mut rgba, idx, track, t_mask * mask);

                if let Some(p) = pct {
                    let frac = (p as f32 / 100.0).clamp(0.08, 1.0);
                    let fh = bar_h * frac;
                    let f_top = bar_top + (bar_h - fh);
                    let fd = sd_rounded_box(
                        px,
                        py,
                        cx,
                        f_top + fh * 0.5,
                        bar_w * 0.5,
                        fh * 0.5,
                        bar_r.min(fh * 0.5),
                    );
                    let f_mask = clamp01(0.5 - fd) * t_mask;
                    if f_mask > 0.0 {
                        blend(&mut rgba, idx, color_for_percent(pct), f_mask * mask);
                    }
                }
            }
        }
    }

    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_expected_rgba_buffer() {
        let buf = render_tray_icon(Some(85.0), Some(30.0), Some(10.0));
        assert_eq!(buf.len(), TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4);
        let non_zero_alpha = buf.chunks_exact(4).filter(|px| px[3] > 0).count();
        assert!(non_zero_alpha > 400);
    }
}
