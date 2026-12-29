use std::fs;

use fontdue::{Font, FontSettings};
use tiny_skia::{
    Color, FillRule, FilterQuality, IntSize, Paint, Path, PathBuilder, Pattern, Pixmap, Shader,
    SpreadMode, Stroke, Transform,
};

use crate::config::*;
use crate::notification::{IslandNotification, ListenerStatus};

pub struct RenderFrame<'a> {
    pub pill_w: f32,
    pub pill_h: f32,
    pub pill_radius: f32,
    pub notification: Option<&'a IslandNotification>,
    pub queue_len: usize,
    pub expanded: bool,
    pub hovered: bool,
    pub progress: f32, // 1.0 -> 0.0
    pub status: ListenerStatus,
}

pub struct Renderer {
    font_regular: Font,
    font_bold: Font,
    pixmap: Pixmap,
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let regular_bytes = load_first_existing(FONT_REGULAR_PATHS)
            .ok_or_else(|| "Font regular Windows tidak ditemukan.".to_string())?;
        let bold_bytes = load_first_existing(FONT_BOLD_PATHS)
            .ok_or_else(|| "Font bold Windows tidak ditemukan.".to_string())?;

        let font_regular = Font::from_bytes(regular_bytes, FontSettings::default())
            .map_err(|e| format!("Gagal memuat font regular: {e}"))?;
        let font_bold = Font::from_bytes(bold_bytes, FontSettings::default())
            .map_err(|e| format!("Gagal memuat font bold: {e}"))?;

        let pixmap = Pixmap::new(CANVAS_W, CANVAS_H)
            .ok_or_else(|| "Gagal membuat pixmap.".to_string())?;

        Ok(Self {
            font_regular,
            font_bold,
            pixmap,
        })
    }

    pub fn pill_rect(pill_w: f32, pill_h: f32) -> (f32, f32, f32, f32) {
        let x = (CANVAS_W as f32 - pill_w) * 0.5;
        let y = TOP_MARGIN;
        (x, y, pill_w, pill_h)
    }

    pub fn render_into_bgra(&mut self, frame: &RenderFrame<'_>, dst_bgra: &mut [u8]) {
        self.pixmap.fill(Color::TRANSPARENT);

        let (x, y, w, h) = Self::pill_rect(frame.pill_w, frame.pill_h);
        let r = frame.pill_radius;

        // 1. Soft drop shadow berlapis
        for i in (1..=6).rev() {
            let spread = i as f32 * 2.1;
            let alpha = ((7 - i) as u8) * 7;
            if let Some(shadow_path) = rounded_rect_path(
                x - spread * 0.6,
                y - spread * 0.15 + i as f32 * 1.1,
                w + spread * 1.2,
                h + spread * 0.85,
                r + spread * 0.55,
            ) {
                let paint = solid_paint([0, 0, 0, alpha]);
                self.pixmap
                    .fill_path(&shadow_path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }

        // 2. Body utama kapsul
        if let Some(pill_path) = rounded_rect_path(x, y, w, h, r) {
            let bg = solid_paint(PILL_BG);
            self.pixmap
                .fill_path(&pill_path, &bg, FillRule::Winding, Transform::identity(), None);

            let border_color = if frame.hovered {
                [95, 100, 122, 185]
            } else {
                PILL_BORDER
            };
            let stroke_paint = solid_paint(border_color);
            let stroke = Stroke {
                width: 1.0,
                ..Stroke::default()
            };
            self.pixmap.stroke_path(
                &pill_path,
                &stroke_paint,
                &stroke,
                Transform::identity(),
                None,
            );
        }

        // 3. Konten berdasarkan mode (Idle vs Notification)
        if let Some(notif) = frame.notification {
            if w > 210.0 {
                let fade = ((w - 210.0) / 90.0).clamp(0.0, 1.0);
                self.draw_notification_content(notif, x, y, w, h, fade, frame);
            }
        } else {
            self.draw_idle_content(x, y, w, h, frame.status, frame.hovered);
        }

        // 4. Konversi premultiplied RGBA -> premultiplied BGRA untuk UpdateLayeredWindow
        let src = self.pixmap.data();
        for (s, d) in src.chunks_exact(4).zip(dst_bgra.chunks_exact_mut(4)) {
            d[0] = s[2]; // B
            d[1] = s[1]; // G
            d[2] = s[0]; // R
            d[3] = s[3]; // A
        }
    }

    fn draw_idle_content(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        status: ListenerStatus,
        hovered: bool,
    ) {
        let dot_color = match status {
            ListenerStatus::Allowed => STATUS_OK_COLOR,
            ListenerStatus::Denied | ListenerStatus::Unavailable => STATUS_WARN_COLOR,
            ListenerStatus::Starting => STATUS_PENDING_COLOR,
        };

        let cy = y + h * 0.5;
        let dot_x = if hovered { x + 19.0 } else { x + 18.0 };
        draw_circle(&mut self.pixmap, dot_x, cy, 4.0, dot_color);

        let label = match (hovered, status) {
            (true, ListenerStatus::Allowed) => "Island Aktif",
            (true, ListenerStatus::Denied) => "Butuh Izin",
            (true, _) => "Mode Demo",
            (false, ListenerStatus::Allowed) => "Standby",
            (false, ListenerStatus::Denied) => "Demo",
            (false, _) => "Island",
        };

        let size = 12.5;
        let baseline = baseline_centered(&self.font_regular, size, cy);
        draw_text(
            &mut self.pixmap,
            &self.font_regular,
            label,
            size,
            dot_x + 12.0,
            baseline,
            TEXT_SECONDARY,
            w - 40.0,
        );
    }

    fn draw_notification_content(
        &mut self,
        notif: &IslandNotification,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fade: f32,
        frame: &RenderFrame<'_>,
    ) {
        if notif.is_screenshot() {
            self.draw_screenshot_content(notif, x, y, w, h, fade, frame);
            return;
        }
        let pad_x = 18.0;
        let accent = accent_color_for_app(&notif.app_name);

        // Avatar lingkaran berisi inisial aplikasi
        let avatar_r = if frame.expanded { 21.0 } else { 19.0 };
        let avatar_cx = x + pad_x + avatar_r;
        let avatar_cy = y + if frame.expanded { 42.0 } else { h * 0.5 - 2.0 };
        draw_circle(&mut self.pixmap, avatar_cx, avatar_cy, avatar_r, with_alpha(accent, fade));

        let initial = notif
            .app_name
            .chars()
            .next()
            .unwrap_or('N')
            .to_uppercase()
            .to_string();
        let init_size = 16.0;
        let init_w = measure_text(&self.font_bold, &initial, init_size);
        let init_base = baseline_centered(&self.font_bold, init_size, avatar_cy);
        draw_text(
            &mut self.pixmap,
            &self.font_bold,
            &initial,
            init_size,
            avatar_cx - init_w * 0.5,
            init_base,
            with_alpha([255, 255, 255, 255], fade),
            avatar_r * 2.0,
        );

        // Area teks kanan
        let text_x = avatar_cx + avatar_r + 14.0;
        let text_max_w = (x + w - pad_x) - text_x;

        // Baris 1: Nama aplikasi + badge antrian
        let app_size = 11.5;
        draw_text(
            &mut self.pixmap,
            &self.font_bold,
            &notif.app_name,
            app_size,
            text_x,
            y + 23.0,
            with_alpha(TEXT_MUTED, fade),
            text_max_w - 50.0,
        );

        if frame.queue_len > 1 {
            let badge = format!("1/{}", frame.queue_len);
            let bw = measure_text(&self.font_bold, &badge, 10.5);
            draw_text(
                &mut self.pixmap,
                &self.font_bold,
                &badge,
                10.5,
                x + w - pad_x - bw,
                y + 22.0,
                with_alpha(accent, fade),
                48.0,
            );
        }

        // Baris 2: Judul notifikasi
        draw_text(
            &mut self.pixmap,
            &self.font_bold,
            &notif.title,
            14.5,
            text_x,
            y + 43.0,
            with_alpha(TEXT_PRIMARY, fade),
            text_max_w,
        );

        // Baris 3+: Body pesan
        if !notif.body.is_empty() {
            let body_size = 12.5;
            if frame.expanded {
                let wrapped = wrap_text(&self.font_regular, &notif.body, body_size, text_max_w, 3);
                for (i, line) in wrapped.iter().enumerate() {
                    draw_text(
                        &mut self.pixmap,
                        &self.font_regular,
                        line,
                        body_size,
                        text_x,
                        y + 64.0 + i as f32 * 17.5,
                        with_alpha(TEXT_SECONDARY, fade),
                        text_max_w,
                    );
                }

                // Petunjuk interaksi bawah
                let hint = if frame.queue_len > 1 {
                    "Klik untuk lanjut ke notifikasi berikutnya"
                } else {
                    "Klik untuk menutup"
                };
                draw_text(
                    &mut self.pixmap,
                    &self.font_regular,
                    hint,
                    10.5,
                    text_x,
                    y + h - 18.0,
                    with_alpha(TEXT_MUTED, fade * 0.85),
                    text_max_w,
                );
            } else {
                draw_text(
                    &mut self.pixmap,
                    &self.font_regular,
                    &notif.body,
                    body_size,
                    text_x,
                    y + 62.0,
                    with_alpha(TEXT_SECONDARY, fade),
                    text_max_w,
                );
            }
        }

        // Progress bar tipis di bagian bawah kapsul
        let bar_margin = 22.0;
        let bar_w = (w - bar_margin * 2.0).max(0.0);
        let bar_h = 3.0;
        let bar_x = x + bar_margin;
        let bar_y = y + h - 9.0;

        if let Some(bg_path) = rounded_rect_path(bar_x, bar_y, bar_w, bar_h, 1.5) {
            let paint = solid_paint(with_alpha(PROGRESS_BG, fade));
            self.pixmap
                .fill_path(&bg_path, &paint, FillRule::Winding, Transform::identity(), None);
        }

        let fill_w = (bar_w * frame.progress.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 1.5 {
            if let Some(fill_path) = rounded_rect_path(bar_x, bar_y, fill_w, bar_h, 1.5) {
                let paint = solid_paint(with_alpha(accent, fade * 0.9));
                self.pixmap.fill_path(
                    &fill_path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
    fn draw_screenshot_content(
        &mut self,
        notif: &IslandNotification,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fade: f32,
        frame: &RenderFrame<'_>,
    ) {
        let Some(image) = notif.image.clone() else {
            return;
        };
        let accent = accent_color_for_app(&notif.app_name);

        if frame.expanded {
            // Header: nama aplikasi + badge antrian
            let pad_x = 18.0;
            draw_text(
                &mut self.pixmap,
                &self.font_bold,
                &notif.app_name,
                11.5,
                x + pad_x,
                y + 24.0,
                with_alpha(TEXT_MUTED, fade),
                w - pad_x * 2.0 - 50.0,
            );
            if frame.queue_len > 1 {
                let badge = format!("1/{}", frame.queue_len);
                let bw = measure_text(&self.font_bold, &badge, 10.5);
                draw_text(
                    &mut self.pixmap,
                    &self.font_bold,
                    &badge,
                    10.5,
                    x + w - pad_x - bw,
                    y + 23.0,
                    with_alpha(accent, fade),
                    48.0,
                );
            }

            // Preview besar berisi penuh area tengah (fit/contain, tanpa crop)
            let img_x = x + 16.0;
            let img_y = y + 34.0;
            let img_w = w - 32.0;
            let img_h = h - 84.0;
            draw_image_fitted(&mut self.pixmap, &image, img_x, img_y, img_w, img_h, 10.0, false);

            // Keterangan + petunjuk klik
            draw_text(
                &mut self.pixmap,
                &self.font_regular,
                &notif.body,
                11.5,
                x + 16.0,
                y + h - 32.0,
                with_alpha(TEXT_SECONDARY, fade),
                img_w,
            );
            let hint = if frame.queue_len > 1 {
                "Klik untuk lanjut ke notifikasi berikutnya"
            } else {
                "Klik untuk menutup"
            };
            draw_text(
                &mut self.pixmap,
                &self.font_regular,
                hint,
                10.5,
                x + 16.0,
                y + h - 16.0,
                with_alpha(TEXT_MUTED, fade * 0.85),
                img_w,
            );
        } else {
            // Peek: thumbnail cover di kiri + teks di kanan
            let thumb_w = 78.0;
            let thumb_h = (h - 24.0).max(24.0);
            draw_image_fitted(
                &mut self.pixmap,
                &image,
                x + 14.0,
                y + 12.0,
                thumb_w,
                thumb_h,
                8.0,
                true,
            );

            let text_x = x + 14.0 + thumb_w + 12.0;
            let text_max_w = (x + w - 18.0) - text_x;
            draw_text(
                &mut self.pixmap,
                &self.font_bold,
                &notif.app_name,
                11.5,
                text_x,
                y + 26.0,
                with_alpha(TEXT_MUTED, fade),
                text_max_w - 50.0,
            );
            if frame.queue_len > 1 {
                let badge = format!("1/{}", frame.queue_len);
                let bw = measure_text(&self.font_bold, &badge, 10.5);
                draw_text(
                    &mut self.pixmap,
                    &self.font_bold,
                    &badge,
                    10.5,
                    x + w - 18.0 - bw,
                    y + 25.0,
                    with_alpha(accent, fade),
                    48.0,
                );
            }
            draw_text(
                &mut self.pixmap,
                &self.font_bold,
                &notif.title,
                14.5,
                text_x,
                y + 47.0,
                with_alpha(TEXT_PRIMARY, fade),
                text_max_w,
            );
            draw_text(
                &mut self.pixmap,
                &self.font_regular,
                &notif.body,
                12.0,
                text_x,
                y + 66.0,
                with_alpha(TEXT_SECONDARY, fade),
                text_max_w,
            );
        }

        // Progress bar (6 detik untuk screenshot)
        let bar_margin = 22.0;
        let bar_w = (w - bar_margin * 2.0).max(0.0);
        let bar_h = 3.0;
        let bar_x = x + bar_margin;
        let bar_y = y + h - 6.0;
        if let Some(bg_path) = rounded_rect_path(bar_x, bar_y, bar_w, bar_h, 1.5) {
            let paint = solid_paint(with_alpha(PROGRESS_BG, fade));
            self.pixmap
                .fill_path(&bg_path, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let fill_w = (bar_w * frame.progress.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 1.5 {
            if let Some(fill_path) = rounded_rect_path(bar_x, bar_y, fill_w, bar_h, 1.5) {
                let paint = solid_paint(with_alpha(accent, fade * 0.9));
                self.pixmap.fill_path(
                    &fill_path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

fn load_first_existing(paths: &[&str]) -> Option<Vec<u8>> {
    for p in paths {
        if let Ok(bytes) = fs::read(p) {
            return Some(bytes);
        }
    }
    None
}

/// Gambar screenshot ke dalam rect rounded.
/// `cover=true`: skala mengisi penuh (crop, untuk thumbnail peek).
/// `cover=false`: skala muat semua (contain, untuk preview expanded).
fn draw_image_fitted(
    pixmap: &mut Pixmap,
    image: &crate::screenshot::ScreenshotImage,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    cover: bool,
) {
    if w <= 1.0 || h <= 1.0 || image.width == 0 || image.height == 0 {
        return;
    }
    let Some(int_size) = IntSize::from_wh(image.width, image.height) else {
        return;
    };
    let Some(src) = Pixmap::from_vec(image.premultiplied_rgba.clone(), int_size) else {
        return;
    };

    let scale_x = w / image.width as f32;
    let scale_y = h / image.height as f32;
    let scale = if cover {
        scale_x.max(scale_y)
    } else {
        scale_x.min(scale_y)
    };
    let drawn_w = image.width as f32 * scale;
    let drawn_h = image.height as f32 * scale;
    let tx = x + (w - drawn_w) * 0.5;
    let ty = y + (h - drawn_h) * 0.5;

    let Some(clip) = rounded_rect_path(x, y, w, h, radius) else {
        return;
    };
    let paint = Paint {
        shader: Pattern::new(
            src.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bicubic,
            1.0,
            Transform::from_row(scale, 0.0, 0.0, scale, tx, ty),
        ),
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(&clip, &paint, FillRule::Winding, Transform::identity(), None);
}

fn solid_paint(rgba: [u8; 4]) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3])),
        anti_alias: true,
        ..Paint::default()
    }
}

fn with_alpha(mut rgba: [u8; 4], factor: f32) -> [u8; 4] {
    rgba[3] = ((rgba[3] as f32) * factor.clamp(0.0, 1.0)).round() as u8;
    rgba
}

fn accent_color_for_app(app_name: &str) -> [u8; 4] {
    const PALETTE: &[[u8; 4]] = &[
        [52, 211, 153, 255],  // Emerald
        [96, 165, 250, 255],  // Sky Blue
        [167, 139, 250, 255], // Violet
        [251, 146, 60, 255],  // Orange
        [244, 114, 182, 255], // Rose
        [56, 189, 248, 255],  // Cyan
    ];
    let hash = app_name
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    PALETTE[hash % PALETTE.len()]
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = 0.5522848 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn draw_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    if let Some(path) = rounded_rect_path(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        let paint = solid_paint(rgba);
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn measure_text(font: &Font, text: &str, size: f32) -> f32 {
    text.chars().map(|c| font.metrics(c, size).advance_width).sum()
}

fn baseline_centered(font: &Font, size: f32, center_y: f32) -> f32 {
    if let Some(lm) = font.horizontal_line_metrics(size) {
        center_y + (lm.ascent + lm.descent) * 0.5 - 1.0
    } else {
        center_y + size * 0.35
    }
}

fn truncate_text(font: &Font, text: &str, size: f32, max_width: f32) -> String {
    if measure_text(font, text, size) <= max_width {
        return text.to_string();
    }
    let ellipsis = "...";
    let ellipsis_w = measure_text(font, ellipsis, size);
    let mut out = String::new();
    let mut w = 0.0;
    for ch in text.chars() {
        let cw = font.metrics(ch, size).advance_width;
        if w + cw + ellipsis_w > max_width {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push_str(ellipsis);
    out
}

fn wrap_text(font: &Font, text: &str, size: f32, max_width: f32, max_lines: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() || max_lines == 0 {
        return Vec::new();
    }

    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut idx = 0;

    while idx < words.len() {
        let word = words[idx];
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };

        if measure_text(font, &candidate, size) <= max_width || current.is_empty() {
            current = candidate;
            idx += 1;
        } else {
            if lines.len() + 1 == max_lines {
                let remaining = format!("{} {}", current, words[idx..].join(" "));
                lines.push(truncate_text(font, &remaining, size, max_width));
                return lines;
            }
            lines.push(current);
            current = String::new();
        }
    }

    if !current.is_empty() {
        lines.push(truncate_text(font, &current, size, max_width));
    }
    lines
}

fn draw_text(
    pixmap: &mut Pixmap,
    font: &Font,
    text: &str,
    size: f32,
    start_x: f32,
    baseline_y: f32,
    color: [u8; 4],
    max_width: f32,
) {
    if max_width <= 8.0 || color[3] == 0 {
        return;
    }
    let fitted = truncate_text(font, text, size, max_width);
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let data = pixmap.data_mut();

    let sr = color[0] as f32 / 255.0;
    let sg = color[1] as f32 / 255.0;
    let sb = color[2] as f32 / 255.0;
    let base_a = color[3] as f32 / 255.0;

    let mut cursor_x = start_x;
    for ch in fitted.chars() {
        let (metrics, bitmap) = font.rasterize(ch, size);
        let gx = (cursor_x + metrics.xmin as f32).round() as i32;
        let gy = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;

        for row in 0..metrics.height as i32 {
            let py = gy + row;
            if py < 0 || py >= ph {
                continue;
            }
            for col in 0..metrics.width as i32 {
                let px = gx + col;
                if px < 0 || px >= pw {
                    continue;
                }
                let cov = bitmap[(row as usize) * metrics.width + (col as usize)];
                if cov == 0 {
                    continue;
                }
                let src_a = (cov as f32 / 255.0) * base_a;
                let inv_a = 1.0 - src_a;
                let idx = ((py as usize) * (pw as usize) + (px as usize)) * 4;

                let dr = data[idx] as f32 / 255.0;
                let dg = data[idx + 1] as f32 / 255.0;
                let db = data[idx + 2] as f32 / 255.0;
                let da = data[idx + 3] as f32 / 255.0;

                data[idx] = ((sr * src_a + dr * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                data[idx + 1] = ((sg * src_a + dg * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                data[idx + 2] = ((sb * src_a + db * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                data[idx + 3] = ((src_a + da * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }

        cursor_x += metrics.advance_width;
    }
}
