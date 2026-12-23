use crate::models::PercentMode;

pub const TRAY_ICON_SIZE: usize = 32;

fn color_for_percent(pct: Option<f64>, light_taskbar: bool) -> [u8; 3] {
    if light_taskbar {
        match pct {
            None => [148, 148, 158],
            Some(v) if v <= 20.0 => [196, 43, 28], // #C42B1C
            Some(v) if v <= 45.0 => [197, 123, 0], // #C57B00
            Some(_) => [15, 123, 77],              // #0F7B4D
        }
    } else {
        match pct {
            None => [96, 96, 108],                   // muted gray
            Some(v) if v <= 20.0 => [255, 107, 107], // coral red #FF6B6B
            Some(v) if v <= 45.0 => [242, 184, 75],  // warm amber #F2B84B
            Some(_) => [76, 195, 138],               // calm emerald #4CC38A
        }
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

fn bar_layout(count: usize) -> (f32, Vec<f32>) {
    match count {
        1 => (6.0, vec![16.0]),
        2 => (5.5, vec![12.0, 20.0]),
        4 => (4.0, vec![7.5, 13.1, 18.9, 24.5]),
        _ => (5.0, vec![9.0, 16.0, 23.0]),
    }
}

/// `values` are remaining percentages: they set the color, and `mode` only sets how full each bar is.
pub fn render_tray_icon(values: &[Option<f64>], mode: PercentMode, light_taskbar: bool) -> Vec<u8> {
    let s = TRAY_ICON_SIZE;
    let sf = s as f32;
    let mut rgba = vec![0u8; s * s * 4];

    let fallback = [None, None, None];
    let slice: &[Option<f64>] = if values.is_empty() {
        &fallback
    } else if values.len() > 4 {
        &values[..4]
    } else {
        values
    };

    let (bg, border, track) = if light_taskbar {
        ([246u8, 246, 248], [196u8, 196, 204], [218u8, 218, 224])
    } else {
        ([28u8, 28, 32], [76u8, 76, 86], [48u8, 48, 56])
    };

    let (bar_w, centers) = bar_layout(slice.len());
    let bar_h = 20.0_f32;
    let bar_top = (sf - bar_h) * 0.5;
    let bar_r = (bar_w * 0.34).min(1.6);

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

            for (cx, pct) in centers.iter().copied().zip(slice.iter().copied()) {
                let td = sd_rounded_box(px, py, cx, bar_top + bar_h * 0.5, bar_w * 0.5, bar_h * 0.5, bar_r);
                let t_mask = clamp01(0.5 - td);
                if t_mask <= 0.0 {
                    continue;
                }
                blend(&mut rgba, idx, track, t_mask * mask);

                if let Some(p) = pct {
                    let frac = (mode.shown(p) as f32 / 100.0).clamp(0.08, 1.0);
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
                        blend(&mut rgba, idx, color_for_percent(pct, light_taskbar), f_mask * mask);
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
    fn renders_expected_rgba_buffer_for_dark_and_light_modes() {
        let buf3_dark = render_tray_icon(&[Some(85.0), Some(30.0), Some(10.0)], PercentMode::Remaining, false);
        assert_eq!(buf3_dark.len(), TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4);
        assert!(buf3_dark.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count() > 400);

        let buf4_light = render_tray_icon(&[Some(90.0), Some(60.0), Some(35.0), Some(12.0)], PercentMode::Remaining, true);
        assert_eq!(buf4_light.len(), TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4);
        assert!(buf4_light.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count() > 400);
        // Center pixel of plate should be brighter in light mode than dark mode
        let corner_idx = (4 * TRAY_ICON_SIZE + 4) * 4;
        assert!(buf4_light[corner_idx] > buf3_dark[corner_idx]);
    }

    #[test]
    fn used_mode_fills_a_low_limit_but_keeps_it_red() {
        let red_pixels = |mode| {
            let buf = render_tray_icon(&[Some(10.0)], mode, false);
            buf.as_chunks::<4>().0.iter().filter(|px| px[..3] == [255, 107, 107]).count()
        };
        assert!(red_pixels(PercentMode::Used) > red_pixels(PercentMode::Remaining) * 5);
    }
}
