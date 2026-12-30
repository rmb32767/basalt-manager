//! 各页面 UI（egui 实现）：概览、内置对话、WebUI、下载与安装、模型、启动参数、运行日志、设置、运行环境检测。

use crate::app::*;
use crate::chat::*;
use crate::config::*;
use crate::engine::*;
use crate::params::*;
use crate::theme;
use crate::util::*;
use crate::widgets;
use eframe::egui::{self, Color32, RichText};
use std::path::Path;
use std::sync::atomic::Ordering;

// ---------------- 通用小工具 ----------------

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

fn row(ui: &mut egui::Ui, label: &str, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [width, 22.0],
            egui::Label::new(RichText::new(label).color(theme::MUTED).size(13.5)),
        );
        add(ui);
    });
}

fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 32))
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        });
}

fn truncate_chars(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        s.to_string()
    } else {
        format!("{}…", chars[..max].iter().collect::<String>())
    }
}

fn thousands(n: i64) -> String {
    let neg = n < 0;
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-{}", out)
    } else {
        out
    }
}

fn gib_text(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1073741824.0)
}

fn log_dir() -> String {
    format!("{}\\logs", config_dir().display())
}

fn status_badge_color(state: &str) -> Color32 {
    match state {
        "完成" => theme::OK,
        "进行中" => theme::WARN,
        "跳过" => theme::FAINT,
        "警告" => theme::WARN,
        "失败" => theme::ERR,
        _ => theme::MUTED,
    }
}

struct MetricData {
    title: &'static str,
    value: String,
    sub: String,
    hist: Vec<f64>,
    color: Color32,
}

pub fn ellipsize_text(p: &egui::Painter, text: &str, font: &egui::FontId, max_w: f32) -> String {
    let w = p.layout_no_wrap(text.to_string(), font.clone(), theme::TEXT).size().x;
    if w <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        let s: String = chars[..n].iter().collect::<String>() + "…";
        if p.layout_no_wrap(s.clone(), font.clone(), theme::TEXT).size().x <= max_w {
            return s;
        }
        n -= 1;
    }
    "…".to_string()
}

fn metric_card(ui: &mut egui::Ui, w: f32, h: f32, c: &MetricData) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let p = ui.painter_at(rect);
    theme::paint_card_grad(&p, rect, 12.0, 0.5, true);
    let left = 14.0_f32;
    let text_w = (w - 28.0).max(10.0);
    // 彩色图标块 + 圆点
    let tile = egui::Rect::from_min_size(egui::pos2(rect.left() + left, rect.top() + 9.0), egui::vec2(20.0, 20.0));
    p.rect_filled(tile, 6.0, theme::with_alpha(c.color, 34));
    p.rect_stroke(tile, 6.0, egui::Stroke::new(1.0_f32, theme::with_alpha(c.color, 84)), egui::StrokeKind::Inside);
    p.circle_filled(tile.center(), 3.2, c.color);
    let title_font = egui::FontId::proportional(11.5);
    let t = ellipsize_text(&p, c.title, &title_font, (text_w - 30.0).max(10.0));
    p.text(
        egui::pos2(rect.left() + left + 29.0, rect.top() + 19.0),
        egui::Align2::LEFT_CENTER,
        t,
        title_font,
        theme::MUTED,
    );
    let value_font = theme::bold_font(20.0);
    let v = ellipsize_text(&p, &c.value, &value_font, text_w);
    p.text(
        egui::pos2(rect.left() + left, rect.top() + 43.0),
        egui::Align2::LEFT_CENTER,
        v,
        value_font,
        theme::TEXT,
    );
    if h >= 86.0 {
        let sub_font = egui::FontId::proportional(10.8);
        let s = ellipsize_text(&p, &c.sub, &sub_font, text_w);
        p.text(
            egui::pos2(rect.left() + left, rect.top() + 66.0),
            egui::Align2::LEFT_CENTER,
            s,
            sub_font,
            theme::FAINT,
        );
    }
    let mut spark_top = h - 28.0;
    if h >= 86.0 && spark_top < 74.0 {
        spark_top = 74.0;
    }
    let mut spark_h = (h - spark_top - 8.0).max(4.0);
    if spark_top + spark_h > h - 4.0 {
        spark_h = (h - 8.0 - spark_top).max(2.0);
    }
    if c.hist.len() >= 2 && spark_h >= 4.0 {
        let sr = egui::Rect::from_min_size(
            egui::pos2(rect.left() + left, rect.top() + spark_top),
            egui::vec2(text_w, spark_h),
        );
        theme::paint_sparkline(&p, sr, &c.hist, c.color);
    }
}

// ---------------- 内置对话自绘辅助 ----------------

fn paint_user_bubble(ui: &mut egui::Ui, text: &str) {
    let total_w = ui.available_width();
    let w = (total_w - 40.0).max(160.0);
    let bubble_max = (w * 0.78).min(640.0);
    let inner_w = (bubble_max - 24.0).max(20.0);
    let font = egui::FontId::proportional(13.0);
    let galley = ui.fonts(|f| f.layout(text.to_string(), font.clone(), theme::TEXT, inner_w));
    let bubble_w = (galley.size().x + 24.0).clamp(64.0, bubble_max);
    let bubble_h = galley.size().y + 18.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total_w, bubble_h + 12.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let br = egui::Rect::from_min_size(
        egui::pos2(rect.left() + total_w - 26.0 - bubble_w, rect.top()),
        egui::vec2(bubble_w, bubble_h),
    );
    p.rect(
        br,
        14.0,
        theme::blend(theme::RAISED, theme::ACCENT, 0.16),
        egui::Stroke::new(1.0_f32, theme::blend(theme::LINE, theme::ACCENT, 0.5)),
        egui::StrokeKind::Inside,
    );
    p.galley(egui::pos2(br.left() + 12.0, br.top() + 9.0), galley, theme::TEXT);
}

fn paint_assistant_header(ui: &mut egui::Ui, mode: &str, streaming: bool, show: bool) {
    if !show {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let ay = rect.top() + 12.0;
    let c = egui::pos2(rect.left() + 27.0, ay);
    p.circle_filled(c, 13.0, theme::with_alpha(theme::ACCENT, 55));
    p.text(c, egui::Align2::CENTER_CENTER, "B", theme::bold_font(13.0), theme::ACCENT);
    p.text(egui::pos2(rect.left() + 40.0, ay), egui::Align2::LEFT_CENTER, "Basalt", theme::bold_font(13.0), theme::TEXT);
    let mut hx = rect.left() + 92.0;
    if !mode.is_empty() && mode != "聊天" {
        let c2 = match mode {
            "执行" => theme::WARN,
            "计划" => theme::OK,
            _ => theme::ACCENT,
        };
        let font = egui::FontId::proportional(11.0);
        let tw = p.layout_no_wrap(mode.to_string(), font.clone(), c2).size().x;
        let bw = (tw + 14.0).max(34.0);
        let br = egui::Rect::from_min_size(egui::pos2(hx, ay - 11.0), egui::vec2(bw, 18.0));
        p.rect(
            br,
            5.0,
            theme::blend(theme::INSET, c2, 0.22),
            egui::Stroke::new(1.0_f32, theme::blend(theme::LINE, c2, 0.45)),
            egui::StrokeKind::Inside,
        );
        p.text(br.center(), egui::Align2::CENTER_CENTER, mode, font, c2);
        hx += bw + 6.0;
    }
    if streaming {
        p.text(
            egui::pos2(hx, ay),
            egui::Align2::LEFT_CENTER,
            "生成中…",
            egui::FontId::proportional(11.0),
            theme::FAINT,
        );
    }
}

fn paint_reasoning(ui: &mut egui::Ui, key: usize, text: &str, streaming: bool, think_ms: i64) {
    let thinking = streaming;
    let id = ui.make_persistent_id(("chat_reason", key));
    let mut open = ui.data_mut(|d| *d.get_temp_mut_or(id, streaming));
    let title = if thinking {
        "正在思考…".to_string()
    } else if think_ms >= 0 {
        format!("思考过程 · 用时 {:.1} 秒", think_ms as f64 / 1000.0)
    } else {
        "思考过程".to_string()
    };
    egui::Frame::new()
        .fill(theme::INSET)
        .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
        .corner_radius(egui::CornerRadius::same(9))
        .inner_margin(egui::Margin {
            left: 15,
            right: 14,
            top: 0,
            bottom: if open { 10 } else { 0 },
        })
        .show(ui, |ui| {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
            let p = ui.painter();
            p.rect_filled(
                egui::Rect::from_min_size(egui::pos2(rect.left() - 15.0, rect.top() + 4.0), egui::vec2(3.0, rect.height() - 8.0)),
                1.0,
                theme::blend(theme::MUTED, theme::BASE, 0.4),
            );
            p.circle_filled(
                egui::pos2(rect.left() + 4.0, rect.top() + 15.0),
                3.5,
                if thinking { theme::ACCENT } else { theme::blend(theme::MUTED, theme::BASE, 0.15) },
            );
            p.text(
                egui::pos2(rect.left() + 16.0, rect.top() + 15.0),
                egui::Align2::LEFT_CENTER,
                title,
                theme::bold_font(11.3),
                theme::MUTED,
            );
            p.text(
                egui::pos2(rect.right() - 8.0, rect.top() + 15.0),
                egui::Align2::CENTER_CENTER,
                if open { "▾" } else { "▸" },
                egui::FontId::proportional(11.0),
                theme::FAINT,
            );
            if resp.clicked() {
                open = !open;
                ui.data_mut(|d| d.insert_temp(id, open));
            }
            if open {
                p.line_segment(
                    [
                        egui::pos2(rect.left() - 3.0, rect.bottom() - 1.0),
                        egui::pos2(rect.right() + 2.0, rect.bottom() - 1.0),
                    ],
                    egui::Stroke::new(1.0_f32, theme::LINE),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(RichText::new(text).size(11.5).color(theme::MUTED))
                        .wrap()
                        .selectable(true),
                );
            }
        });
    ui.add_space(8.0);
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((n >> 18) & 63) as usize] as char);
        out.push(B64_TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { B64_TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64_TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    out
}

fn image_data_url(path: &str, bytes: &[u8]) -> String {
    let low = path.to_lowercase();
    let mime = if low.ends_with(".jpg") || low.ends_with(".jpeg") {
        "image/jpeg"
    } else if low.ends_with(".webp") {
        "image/webp"
    } else if low.ends_with(".bmp") {
        "image/bmp"
    } else if low.ends_with(".gif") {
        "image/gif"
    } else {
        "image/png"
    };
    format!("data:{};base64,{}", mime, b64_encode(bytes))
}

fn load_data_url_texture(ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
    let idx = url.find("base64,")?;
    let data = b64_decode(&url[idx + 7..]);
    let img = image::load_from_memory(&data).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba.into_raw());
    let mut hsh: u64 = 1469598103934665603;
    for b in url.bytes() {
        hsh ^= b as u64;
        hsh = hsh.wrapping_mul(1099511628211);
    }
    Some(ctx.load_texture(format!("chat_img_{:x}", hsh), ci, egui::TextureOptions::LINEAR))
}

fn paint_user_bubble_img(ui: &mut egui::Ui, text: &str, imgs: &[String], texs: &std::collections::HashMap<String, egui::TextureHandle>) {
    let total_w = ui.available_width();
    let w = (total_w - 40.0).max(160.0);
    let bubble_max = (w * 0.78).min(640.0);
    let inner_w = (bubble_max - 24.0).max(20.0);
    let text_font = egui::FontId::proportional(13.0);
    let galley = ui.fonts(|f| f.layout(text.to_string(), text_font.clone(), theme::TEXT, inner_w));
    let text_w = if text.trim().is_empty() { 0.0 } else { galley.size().x };
    let text_h = if text.trim().is_empty() { 0.0 } else { galley.size().y };
    let mut iw_list: Vec<(f32, Option<&egui::TextureHandle>)> = Vec::new();
    let mut row_w = 0.0f32;
    for u in imgs {
        let tex = texs.get(u);
        let mut iw = 86.0f32;
        if let Some(t) = tex {
            let sz = t.size_vec2();
            if sz.y > 0.0 {
                iw = 104.0 * sz.x / sz.y;
            }
        }
        iw = iw.min(inner_w);
        if row_w > 0.0 && row_w + 6.0 + iw + 60.0 > bubble_max - 24.0 + 24.0 {
            break;
        }
        iw_list.push((iw, tex));
        row_w += if row_w > 0.0 { iw + 6.0 } else { iw };
    }
    let img_h = if iw_list.is_empty() { 0.0 } else { 104.0 + 8.0 };
    let bubble_w = (text_w.max(row_w) + 24.0).clamp(64.0, bubble_max);
    let bubble_h = 9.0 + img_h + text_h + 9.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total_w, bubble_h + 12.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let br = egui::Rect::from_min_size(
        egui::pos2(rect.left() + total_w - 26.0 - bubble_w, rect.top()),
        egui::vec2(bubble_w, bubble_h),
    );
    p.rect(
        br,
        14.0,
        theme::blend(theme::RAISED, theme::ACCENT, 0.16),
        egui::Stroke::new(1.0_f32, theme::blend(theme::LINE, theme::ACCENT, 0.5)),
        egui::StrokeKind::Inside,
    );
    let mut cy = br.top() + 9.0;
    if !iw_list.is_empty() {
        let mut ix = br.left() + 12.0;
        for (iw, tex) in &iw_list {
            let ir = egui::Rect::from_min_size(egui::pos2(ix, cy), egui::vec2(*iw, 104.0));
            if let Some(t) = tex {
                p.image(t.id(), ir, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            } else {
                p.rect(ir, 6.0, theme::INSET, egui::Stroke::new(1.0_f32, theme::LINE), egui::StrokeKind::Inside);
                p.text(ir.center(), egui::Align2::CENTER_CENTER, "图片", egui::FontId::proportional(11.0), theme::FAINT);
            }
            ix += iw + 6.0;
        }
        cy += 104.0 + 8.0;
    }
    if !text.trim().is_empty() {
        p.galley(egui::pos2(br.left() + 12.0, cy), galley, theme::TEXT);
    }
}

fn paint_ask_card(
    ui: &mut egui::Ui,
    st: &std::sync::Arc<crate::chat::AskState>,
    custom: &mut String,
    answer: &mut Option<(Vec<String>, String)>,
) {
    let selected = st.selected();
    egui::Frame::new()
        .fill(theme::blend(theme::INSET, theme::WARN, 0.08))
        .stroke(egui::Stroke::new(1.2_f32, theme::blend(theme::LINE, theme::WARN, 0.55)))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin {
            left: 14,
            right: 14,
            top: 8,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(680.0));
            ui.label(RichText::new("AUK · 需要你的选择").font(theme::bold_font(11.0)).color(theme::WARN));
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(&st.question).size(13.0).color(theme::TEXT)).wrap());
            ui.add_space(6.0);
            for op in &st.options {
                let sel = selected.iter().any(|s| s == &op.label);
                let h = if op.description.is_empty() { 34.0 } else { 48.0 };
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
                let p = ui.painter_at(rect);
                let bg = if sel {
                    theme::with_alpha(theme::ACCENT, 58)
                } else {
                    theme::blend(theme::INSET, theme::RAISED, 0.55)
                };
                let stc = if sel { theme::ACCENT } else { theme::LINE };
                p.rect(rect, 8.0, bg, egui::Stroke::new(1.0_f32, stc), egui::StrokeKind::Inside);
                let mark = if st.multi {
                    if sel { "☑" } else { "☐" }
                } else if sel {
                    "●"
                } else {
                    "○"
                };
                let mc = if sel { theme::BASE } else { theme::FAINT };
                p.text(
                    egui::pos2(rect.left() + 14.0, rect.top() + h / 2.0),
                    egui::Align2::LEFT_CENTER,
                    mark,
                    egui::FontId::proportional(12.0),
                    mc,
                );
                let ly = if op.description.is_empty() { rect.top() + h / 2.0 } else { rect.top() + 14.0 };
                p.text(
                    egui::pos2(rect.left() + 34.0, ly),
                    egui::Align2::LEFT_CENTER,
                    &op.label,
                    theme::bold_font(12.0),
                    if sel { theme::TEXT } else { theme::MUTED },
                );
                if !op.description.is_empty() {
                    p.text(
                        egui::pos2(rect.left() + 34.0, rect.top() + 34.0),
                        egui::Align2::LEFT_CENTER,
                        &op.description,
                        egui::FontId::proportional(11.0),
                        theme::FAINT,
                    );
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    if st.multi {
                        st.toggle(&op.label);
                    } else {
                        *answer = Some((vec![op.label.clone()], custom.clone()));
                    }
                }
                ui.add_space(6.0);
            }
            if st.allow_custom {
                egui::Frame::new()
                    .fill(theme::RAISED)
                    .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 10,
                        top: 6,
                        bottom: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::TextEdit::singleline(custom)
                                .frame(false)
                                .desired_width(f32::INFINITY)
                                .font(egui::FontId::proportional(12.0))
                                .text_color(theme::TEXT)
                                .hint_text(RichText::new("其他/补充说明（可选）").size(11.0).color(theme::FAINT)),
                        );
                    });
                ui.add_space(6.0);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, "提交回答", theme::Btn::Primary, true, 86.0, 30.0).clicked() {
                    *answer = Some((selected.clone(), custom.clone()));
                }
            });
        });
}

fn paint_tool_card(ui: &mut egui::Ui, key: (usize, usize), tc: &mut crate::chat::ToolCall) {
    let status_color = if tc.result.is_empty() && !tc.ok {
        theme::ACCENT
    } else if tc.ok {
        theme::OK
    } else {
        theme::ERR
    };
    let running = tc.running || (tc.result.is_empty() && !tc.ok);
    let stroke = if running {
        theme::blend(theme::LINE, theme::ACCENT, 0.6)
    } else {
        theme::LINE
    };
    let frame_resp = egui::Frame::new()
        .fill(theme::INSET)
        .stroke(egui::Stroke::new(1.0_f32, stroke))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin {
            left: 13,
            right: 13,
            top: 7,
            bottom: if tc.expanded && !tc.result.is_empty() { 10 } else { 8 },
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new("●").size(10.0).color(status_color));
                ui.label(RichText::new(if tc.name.is_empty() { "工具" } else { &tc.name }).font(theme::bold_font(12.0)).color(theme::TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(if tc.expanded { "▴" } else { "▾" })
                            .size(11.0)
                            .color(theme::FAINT),
                    );
                    let status = if running {
                        "运行中…".to_string()
                    } else if tc.ok {
                        format!("完成 {:.1}s", tc.elapsed_ms as f64 / 1000.0)
                    } else {
                        format!("失败 {:.1}s", tc.elapsed_ms as f64 / 1000.0)
                    };
                    ui.label(RichText::new(status).size(11.0).color(status_color));
                });
            });
            if !tc.arguments.trim().is_empty() {
                let summary = truncate_chars(&tc.arguments, 120);
                ui.add(egui::Label::new(RichText::new(summary).size(11.0).color(theme::MUTED)).truncate());
            }
            if tc.expanded && !tc.result.trim().is_empty() {
                ui.add_space(4.0);
                let res = truncate_chars(&tc.result, 5000);
                ui.add(
                    egui::Label::new(RichText::new(res).monospace().size(11.5).color(Color32::from_rgb(205, 214, 222)))
                        .wrap()
                        .selectable(true),
                );
            }
        });
    let click = ui.interact(frame_resp.response.rect, ui.make_persistent_id(("chat_tool", key)), egui::Sense::click());
    if click.clicked() {
        tc.expanded = !tc.expanded;
    }
}

fn api_samples(url: &str, model: &str) -> String {
    let q = "\"";
    let esc = |s: &str| format!("\\{}", s);
    let py = |v: &str| format!("'{}'", v.replace('\'', "\\'"));
    let mut sb = String::new();
    sb.push_str("=== curl（Windows 命令行，非流式） ===\n");
    let json = format!(
        "{{{}{}:{}{},{}{}:[{{{}{}:{}{},{}{}:{}{}}}],{}{}:false}}",
        esc(q), "model", esc(q), model, esc(q), "messages", esc(q), "role", esc(q), "user", esc(q), "content", esc(q), "Hello", esc(q), "stream"
    );
    sb.push_str(&format!("curl -s {} ^\n", url));
    sb.push_str(&format!("  -H {}Content-Type: application/json{} ^\n", q, q));
    sb.push_str(&format!("  -d {}{}{}\n\n", q, json, q));
    sb.push_str("=== Python（requests，非流式） ===\n");
    sb.push_str("import requests\n");
    sb.push_str(&format!("r = requests.post({}, json={{\n", py(url)));
    sb.push_str(&format!("    'model': {},\n", py(model)));
    sb.push_str("    'messages': [{'role': 'user', 'content': 'Hello'}],\n");
    sb.push_str("    'stream': False,\n");
    sb.push_str("}, timeout=120)\n");
    sb.push_str("print(r.json()['choices'][0]['message']['content'])\n\n");
    sb.push_str("=== Python（OpenAI SDK，流式） ===\n");
    let mut base_url = url.to_string();
    if base_url.to_lowercase().ends_with("/chat/completions") {
        let n = base_url.len() - "/chat/completions".len();
        base_url.truncate(n);
    }
    sb.push_str("from openai import OpenAI\n");
    sb.push_str(&format!("client = OpenAI(base_url={}, api_key='not-needed')\n", py(&base_url)));
    sb.push_str("stream = client.chat.completions.create(\n");
    sb.push_str(&format!("    model={},\n", py(model)));
    sb.push_str("    messages=[{'role': 'user', 'content': 'Hello'}],\n");
    sb.push_str("    stream=True,\n");
    sb.push_str(")\n");
    sb.push_str("for chunk in stream:\n");
    sb.push_str("    delta = chunk.choices[0].delta\n");
    sb.push_str("    if delta.content:\n");
    sb.push_str("        print(delta.content, end='', flush=True)\n\n");
    sb.push_str("=== 说明 ===\n");
    sb.push_str("· model 字段必填；当前单模型服务器接受任意非空名称。\n");
    sb.push_str("· 流式输出为 SSE：每行以 data: 开头，最后以 data: [DONE] 结束。\n");
    sb.push_str("· 若启用了 API 密钥，请在请求头加上 Authorization: Bearer <密钥>。\n");
    sb
}

impl BasaltApp {
    /// 窗口创建后处理启动参数（--autostart 等）。
    pub fn handle_startup(&mut self, autostart: bool) {
        self.refresh_versions();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let first = args
            .first()
            .map(|s| s.trim_start_matches(['/', '-']).to_lowercase())
            .unwrap_or_default();
        let test_arg = args.get(1).cloned().unwrap_or_default();
        // 与 VB MainForm.FormShown 一致：chattest / runmock 测试模式。
        if first == "chattest" {
            let parts: Vec<&str> = test_arg.split('|').collect();
            if parts.len() >= 3 {
                self.page = Page::Chat;
                self.chat_ui.url = parts[0].to_string();
                self.chat_ui.system_prompt = "你是一个乐于助人的 AI 助手。".into();
                self.chat_ui.stream = true;
                self.test_out = parts[2].to_string();
                self.new_conversation();
                self.chat_input = parts[1].to_string();
                self.send_chat();
            }
        }
        if first == "runmock" {
            let dir = test_arg.clone();
            let _ = std::fs::create_dir_all(&dir);
            self.allow_close = true;
            self.page = Page::Run;
            let mut port = self.settings.default_port;
            while !port_free(port) && port < self.settings.default_port + 20 {
                port += 1;
            }
            self.host = LOOPBACK_HOST.into();
            self.port = port;
            self.update_monitor_cfg();
            let mut mock_args = format!("serve --mock-engine --host {} --port {}", LOOPBACK_HOST, port);
            let py = self.settings.venv_python();
            if Path::new(&py).is_file() {
                mock_args.push_str(&format!(" --python {}", quote(&py)));
            }
            self.start_server(&mock_args);
            self.runmock_dir = dir;
            self.runmock_port = port;
            self.runmock_started = Some(std::time::Instant::now());
        }
        if first == "smarttest" {
            let parts: Vec<&str> = test_arg.split('|').collect();
            let dir = parts.first().cloned().unwrap_or_default().to_string();
            let sleep_secs: u64 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(6);
            let _ = std::fs::create_dir_all(&dir);
            self.allow_close = true;
            self.page = Page::Home;
            let mut port = self.settings.default_port;
            while !port_free(port) && port < self.settings.default_port + 20 {
                port += 1;
            }
            self.host = LOOPBACK_HOST.into();
            self.port = port;
            self.settings.smart_start = true;
            self.settings.smart_sleep_minutes = 1;
            self.update_monitor_cfg();
            let args = format!("serve --mock-engine --host {} --port {}", LOOPBACK_HOST, port);
            self.start_server(&args);
            crate::smart::set_sleep_secs(sleep_secs);
            self.smart_test_dir = dir;
            self.smart_test_port = port;
            self.smart_test_sleep_secs = sleep_secs;
            self.smart_test_started = Some(std::time::Instant::now());
        }
        if first == "mdtest" {
            let parts: Vec<&str> = test_arg.split('|').collect();
            let dir = parts.first().cloned().unwrap_or_default().to_string();
            let part = parts.get(1).copied().unwrap_or("1");
            let _ = std::fs::create_dir_all(&dir);
            self.allow_close = true;
            self.page = Page::Chat;
            let sample: String = if part == "4" {
                format!("{}\n\n{}\n\n{}", MD_SAMPLE_1, MD_SAMPLE_2, MD_SAMPLE_3)
            } else if part == "3" {
                MD_SAMPLE_3.to_string()
            } else if part == "2" {
                MD_SAMPLE_2.to_string()
            } else {
                MD_SAMPLE_1.to_string()
            };
            let (y, mo, d, h, mi, s) = crate::selfcheck::local_now();
            let now = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+08:00", y, mo, d, h, mi, s);
            let mut conv = ChatConversation {
                id: "mdtest".into(),
                title: "Markdown 渲染测试".into(),
                created_at: now.clone(),
                updated_at: now,
                messages: Vec::new(),
            };
            conv.messages.push(ChatMessage {
                role: "assistant".into(),
                content: sample.clone(),
                think_ms: -1,
                ..Default::default()
            });
            self.convs.insert(0, conv);
            self.active_conv = 0;
            self.md_test_dir = dir;
        }
        let test_mode = matches!(first.as_str(), "chattest" | "uitest" | "runmock" | "smarttest" | "mdtest");
        if autostart && self.settings.auto_start_run && !test_mode {
            let last = self.settings.last_model.clone();
            if self.settings.engine_installed() && !last.trim().is_empty() && Path::new(&last).is_file() {
                self.log("开机自启：自动启动服务器");
                self.model_path = last;
                self.start_model_server();
            } else {
                self.log("开机自启：缺少引擎或模型，跳过自动启动");
            }
        }
    }

    // ---------------- 概览 ----------------

    pub fn ui_home(&mut self, ui: &mut egui::Ui) {
        let online = self.mon.engine.online;
        let smart_state = crate::smart::state();
        let smart_on = self.settings.smart_start && smart_state != crate::smart::STATE_OFF;
        let smart_sleeping = smart_state == crate::smart::STATE_SLEEPING;
        let (status_text, status_color) = if self.stopping {
            ("正在停止…".to_string(), theme::MUTED)
        } else if smart_on && smart_sleeping {
            ("智能启动中（休眠中）".to_string(), theme::INFO)
        } else if smart_on && smart_state == crate::smart::STATE_STARTING {
            ("智能启动中（启动中）".to_string(), theme::INFO)
        } else if smart_on && smart_state == crate::smart::STATE_RUNNING {
            ("智能启动中（运行中）".to_string(), theme::INFO)
        } else if online {
            let mut t = "运行中".to_string();
            if !self.mon.engine.model.is_empty() {
                t.push_str(" · ");
                t.push_str(&self.mon.engine.model);
            }
            t.push_str(&format!(" · {}", self.base_url().replace("http://", "")));
            (t, theme::OK)
        } else if self.settings.engine_installed() {
            ("服务器未启动 · 引擎已就绪".to_string(), theme::MUTED)
        } else {
            ("服务器未启动 · 引擎未安装".to_string(), theme::MUTED)
        };
        let e = &self.mon.engine;
        let mut head = "每 2 秒采样".to_string();
        if online {
            if e.max_context > 0 {
                head.push_str(&format!(" · 上下文 {}", thousands(e.max_context)));
            }
            if e.expert_total > 0 {
                head.push_str(&format!(" · 专家 {}/{}", e.expert_slots, e.expert_total));
            }
        }
        let mut head_color = if online { theme::OK } else { theme::FAINT };
        // 系统提交内存（虚拟内存）余量告警：分页文件过小/被占满时，任何程序（含启动器、
        // 引擎、nvidia-smi）都可能分配失败而闪退或弹“应用程序错误”。
        let low_commit = self.mon.commit_total > 0
            && self.mon.commit_avail < 2 * 1024 * 1024 * 1024
            && (online || self.running || crate::smart::active());
        if low_commit {
            head = format!(
                "虚拟内存不足：剩余 {} / {}，请在「系统属性→高级→性能→虚拟内存」中改为自动管理或增大分页文件，否则启动器/引擎可能闪退",
                human_size(self.mon.commit_avail as i64),
                human_size(self.mon.commit_total as i64)
            );
            head_color = if self.mon.commit_avail < 768 * 1024 * 1024 { theme::ERR } else { theme::WARN };
        }

        let m = &self.mon;
        let mut cards: Vec<MetricData> = Vec::new();
        let c_cpu = Color32::from_rgb(96, 150, 245);
        let c_ram = Color32::from_rgb(70, 180, 170);
        let c_net = Color32::from_rgb(150, 165, 185);

        cards.push(MetricData {
            title: "CPU 使用率",
            value: format!("{:.1} %", m.cpu_pct),
            sub: format!("{} 个逻辑核心", m.cpu_count),
            hist: self.mon_hist[0].clone(),
            color: c_cpu,
        });
        let ram_pct = if m.ram_total > 0 { m.ram_used as f64 * 100.0 / m.ram_total as f64 } else { 0.0 };
        let mut ram_sub = format!("{:.1}% 已用", ram_pct);
        if m.commit_total > 0 {
            ram_sub.push_str(&format!(" · 提交余量 {}", human_size(m.commit_avail as i64)));
        }
        cards.push(MetricData {
            title: "内存",
            value: format!("{} / {}", gib_text(m.ram_used), gib_text(m.ram_total)),
            sub: ram_sub,
            hist: self.mon_hist[1].clone(),
            color: c_ram,
        });
        if m.has_gpu && m.vram_total_mib > 0 {
            let vram_pct = m.vram_used_mib as f64 * 100.0 / m.vram_total_mib as f64;
            let mut gpu_name = m.gpu_name.clone();
            if m.gpu_count > 1 {
                gpu_name.push_str(&format!(" ×{}", m.gpu_count));
            }
            cards.push(MetricData {
                title: "GPU 负载",
                value: format!("{:.0} %", m.gpu_util),
                sub: format!("{} · {:.0}°C · {:.1} W", gpu_name, m.gpu_temp, m.gpu_power),
                hist: self.mon_hist[2].clone(),
                color: theme::ACCENT,
            });
            cards.push(MetricData {
                title: "显存占用",
                value: format!("{:.1} / {:.1} GB", m.vram_used_mib as f64 / 1024.0, m.vram_total_mib as f64 / 1024.0),
                sub: format!("{:.1}% 已用", vram_pct),
                hist: self.mon_hist[3].clone(),
                color: theme::ACCENT,
            });
        } else {
            cards.push(MetricData {
                title: "GPU 负载",
                value: "-- %".into(),
                sub: "未检测到 NVIDIA 显卡".into(),
                hist: Vec::new(),
                color: theme::ACCENT,
            });
            cards.push(MetricData {
                title: "显存占用",
                value: "-- GB".into(),
                sub: "未检测到 NVIDIA 显卡".into(),
                hist: Vec::new(),
                color: theme::ACCENT,
            });
        }
        if m.disk_total > 0 {
            let used_pct = (m.disk_total - m.disk_free) as f64 * 100.0 / m.disk_total as f64;
            cards.push(MetricData {
                title: "磁盘",
                value: format!("{} 可用", human_size(m.disk_free as i64)),
                sub: format!("共 {} · 已用 {:.0}%", human_size(m.disk_total as i64), used_pct),
                hist: self.mon_hist[4].clone(),
                color: theme::OK,
            });
        } else {
            cards.push(MetricData {
                title: "磁盘",
                value: "-- GB 可用".into(),
                sub: "无法读取磁盘信息".into(),
                hist: Vec::new(),
                color: theme::OK,
            });
        }
        cards.push(MetricData {
            title: "网络",
            value: format!("↓ {}", human_speed(m.net_down)),
            sub: format!("↑ {} 上传", human_speed(m.net_up)),
            hist: self.mon_hist[5].clone(),
            color: c_net,
        });
        if online {
            let decode_text = if e.has_decode { format!("{:.1} token/s", e.decode_tps) } else { "-- token/s".into() };
            let decode_sub = format!(
                "状态 {} · 槽位 {} · 排队 {} · 请求 {}",
                e.state_label(),
                e.running,
                e.waiting,
                e.requests_total
            );
            cards.push(MetricData {
                title: "引擎解码",
                value: decode_text,
                sub: decode_sub,
                hist: self.mon_hist[6].clone(),
                color: theme::OK,
            });
            let prefill_text = if e.has_prefill { format!("{:.1} token/s", e.prefill_tps) } else { "-- token/s".into() };
            let mut prefill_sub = "尚无请求记录".to_string();
            if e.has_last_request {
                prefill_sub = format!("最近 {} token", thousands(e.last_prompt_tokens as i64));
                if e.last_ttft_s > 0.0 {
                    prefill_sub.push_str(&format!(" · 首字 {:.0} ms", e.last_ttft_s * 1000.0));
                }
                if e.last_draft_offered > 0 {
                    prefill_sub.push_str(&format!(" · 草稿 {}/{}", e.last_draft_accepted, e.last_draft_offered));
                }
            } else if e.prefix_hit_pct > 0.0 {
                prefill_sub = format!("前缀缓存命中 {:.1}%", e.prefix_hit_pct);
            }
            cards.push(MetricData {
                title: "引擎预填充",
                value: prefill_text,
                sub: prefill_sub,
                hist: self.mon_hist[7].clone(),
                color: theme::WARN,
            });
        } else {
            cards.push(MetricData {
                title: "引擎解码",
                value: "-- token/s".into(),
                sub: "引擎未运行".into(),
                hist: Vec::new(),
                color: theme::OK,
            });
            cards.push(MetricData {
                title: "引擎预填充",
                value: "-- token/s".into(),
                sub: "尚无请求记录".into(),
                hist: Vec::new(),
                color: theme::WARN,
            });
        }

        let mut start = false;
        let mut stop = false;
        let mut open = false;
        egui::Frame::new()
            .inner_margin(egui::Margin { left: 10, right: 10, top: 6, bottom: 8 })
            .show(ui, |ui| {
                // 状态行（高 30）
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 30.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new(&status_text).size(13.0).color(status_color));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_space(4.0);
                            ui.label(RichText::new("分钟").size(12.0).color(theme::FAINT));
                            let r = theme::num_edit(ui, 72.0, |ui| {
                                ui.add(
                                    egui::DragValue::new(&mut self.settings.smart_sleep_minutes)
                                        .range(1..=1440)
                                        .speed(0.5),
                                )
                            });
                            if r.changed() {
                                self.settings.smart_sleep_minutes = self.settings.smart_sleep_minutes.clamp(1, 1440);
                                crate::smart::set_sleep_secs((self.settings.smart_sleep_minutes as u64) * 60);
                                self.save_config();
                            }
                            ui.add_space(2.0);
                            ui.label(RichText::new("休眠时间").size(12.0).color(theme::FAINT));
                            ui.add_space(10.0);
                            if theme::checkbox(ui, &mut self.settings.smart_start, "智能启动").changed() {
                                let on = self.settings.smart_start;
                                self.save_config();
                                if on {
                                    crate::smart::set_sleep_secs((self.settings.smart_sleep_minutes.clamp(1, 1440) as u64) * 60);
                                    self.push_log("=== 已开启智能启动：空闲达到休眠时间后自动休眠，任意请求自动唤醒（下次启动生效）");
                                } else {
                                    self.push_log("=== 已关闭智能启动");
                                    if crate::smart::sleeping() {
                                        self.stop_server();
                                    }
                                }
                            }
                        });
                    },
                );
                // 标题行（高 32）
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new(&head).size(11.3).color(head_color));
                    },
                );
                // 4×2 指标卡网格（高 228）
                let gap_x = 10.0_f32;
                let gap_y = 8.0_f32;
                let avail_w = ui.available_width();
                let card_w = ((avail_w - gap_x * 3.0) / 4.0).floor();
                let card_h = ((228.0 - gap_y) / 2.0).floor();
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(gap_x, gap_y);
                    for r in 0..2 {
                        ui.horizontal(|ui| {
                            for i in 0..4 {
                                metric_card(ui, card_w, card_h, &cards[r * 4 + i]);
                            }
                        });
                    }
                });
                // 底部按钮行（高 60，右对齐，右内边距 16）
                let remain = ui.available_height();
                ui.add_space((remain - 60.0).max(0.0));
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 60.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.add_space(16.0);
                        let smart_active = crate::smart::active();
                        let stop_enabled = online || smart_active;
                        let start_enabled = if smart_sleeping { true } else { !online && !smart_active };
                        if theme::flat_action(ui, "停止", theme::STOP_RED, theme::STOP_RED_HOVER, stop_enabled, 104.0, 44.0).clicked() {
                            stop = true;
                        }
                        if theme::flat_action(ui, "启动", theme::START_GREEN, theme::START_GREEN_HOVER, start_enabled, 104.0, 44.0).clicked() {
                            start = true;
                        }
                        if theme::flat_action(ui, "打开 WebUI", theme::ACCENT, theme::ACCENT_HOVER, true, 132.0, 44.0).clicked() {
                            open = true;
                        }
                    },
                );
            });
        if start {
            if smart_sleeping {
                crate::smart::wake();
            } else if !self.settings.engine_installed() {
                self.dialog("无法启动", "尚未安装 Basalt 引擎，请先在「下载」页安装。");
                self.page = Page::Download;
            } else if self.build_command_args().is_empty() {
                self.dialog("无法启动", "请先在「模型」页中选择模型。");
                self.page = Page::ModelList;
                self.refresh_models();
            } else {
                self.start_model_server();
            }
        }
        if stop {
            self.stopping = true;
            self.stop_server();
        }
        if open {
            let url = format!("{}/", self.base_url());
            if let Err(err) = open_web(&url, &self.settings.web_open_mode) {
                self.dialog("打开 WebUI", &format!("打开 WebUI 失败：{}", err));
            }
        }
    }

    // ---------------- WebUI ----------------


    pub fn ui_webui(&mut self, ui: &mut egui::Ui) {
        let mut open_browser = false;
        let mut refresh = false;
        let mut lan_click = false;

        let w = ui.available_width();
        let h = ui.available_height();
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let bar_h = 44.0_f32;

        let up_host = if self.settings.api_host.is_empty() {
            LOOPBACK_HOST.to_string()
        } else {
            self.settings.api_host.clone()
        };
        let lan = if up_host.eq_ignore_ascii_case(DEFAULT_LISTEN_HOST) {
            lan_url(self.port)
        } else {
            String::new()
        };

        // 主体区域（顶栏之下）：离屏渲染，由 egui 贴图显示
        let full = ui.available_rect_before_wrap();
        let body_rect = egui::Rect::from_min_size(
            egui::pos2(full.min.x, full.min.y + bar_h),
            egui::vec2(w, (h - bar_h).max(1.0)),
        );
        let ppp = ui.ctx().pixels_per_point();
        let px = [
            (body_rect.min.x * ppp).round() as i32,
            (body_rect.min.y * ppp).round() as i32,
            (body_rect.width() * ppp).round().max(1.0) as i32,
            (body_rect.height() * ppp).round().max(1.0) as i32,
        ];
        let prev_rect = self.webui_last_rect;
        self.webui_last_rect = px;
        // 贴图目标矩形与物理像素对齐：1 纹素 = 1 物理像素，避免非整数缩放导致发虚
        let img_rect = egui::Rect::from_min_size(
            egui::pos2(px[0] as f32 / ppp, px[1] as f32 / ppp),
            egui::vec2(px[2] as f32 / ppp, px[3] as f32 / ppp),
        );

        // 地址、在线状态变化或首次进入页面时同步（内部探测 /health）
        let up = self.webui_endpoint();
        let mon_online = self.mon.engine.online;
        let first_visible = !self.webui_visible;
        let endpoint_changed = up != self.webui_last_upstream;
        let mon_changed = self.webui_mon_online != Some(mon_online);
        self.webui_mon_online = Some(mon_online);
        if first_visible {
            self.webui_visible = true;
        }
        if self.webui_fail.is_empty() && (first_visible || endpoint_changed || mon_changed) {
            if self.webui_view == 0 {
                self.webui_ensure_view();
            }
            if self.webui_view != 0 {
                self.webui_apply_rect(px, ppp);
            }
            self.webui_sync(true, first_visible || endpoint_changed);
        } else if self.webui_view != 0 && (prev_rect != px || (self.webui_zoom - ppp).abs() > 0.001) {
            self.webui_apply_rect(px, ppp);
        }

        // ---- 顶栏（高 44） ----
        ui.allocate_ui_with_layout(egui::vec2(w, bar_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, bar_h), egui::Sense::hover());
            {
                let p = ui.painter();
                p.line_segment(
                    [
                        egui::pos2(rect.left(), rect.bottom() - 0.5),
                        egui::pos2(rect.right(), rect.bottom() - 0.5),
                    ],
                    egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
                );
            }
            let inner = rect.shrink2(egui::vec2(16.0, 4.0));
            let mut cui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            cui.spacing_mut().item_spacing.x = 6.0;
            let status_text = self.webui_status.clone();
            cui.label(RichText::new(status_text).size(11.0).color(theme::FAINT));
            cui.add_space(4.0);
            let mk = |ui: &mut egui::Ui, text: &str, kind: theme::Btn, enabled: bool| -> egui::Response {
                let tw = ui.fonts(|f| {
                    f.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.5), theme::TEXT)
                        .size()
                        .x
                });
                theme::button(ui, text, kind, enabled, tw + 16.0, 28.0)
            };
            if mk(&mut cui, "局域网地址", theme::Btn::Normal, !lan.is_empty()).clicked() {
                lan_click = true;
            }
            if mk(&mut cui, "用默认浏览器打开", theme::Btn::Normal, true).clicked() {
                open_browser = true;
            }
            if mk(&mut cui, "刷新", theme::Btn::Primary, true).clicked() {
                refresh = true;
            }
        });

        // ---- 页面主体（自绘贴图） ----
        let body_h = (h - bar_h).max(50.0);
        let online = self.webui_service_up.unwrap_or(false);
        let fail_text = self.webui_fail.clone();
        let probing = self.webui_probe_rx.is_some() && self.webui_service_up.is_none();
        let show_offline = fail_text.is_empty() && !online && !probing;
        let show_fail = !fail_text.is_empty();
        let tex_id = self.webui_tex.as_ref().map(|t| t.id());
        let view = self.webui_view;
        ui.allocate_ui_with_layout(egui::vec2(w, body_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, body_h), egui::Sense::hover());
            let p = ui.painter_at(rect.expand(1.0));
            theme::paint_backdrop(&p, rect);
            if show_offline {
                let lines = [
                    "WebUI 服务未启动",
                    "",
                    "请先在左侧「运行」页启动引擎，然后回到本页。",
                    "服务就绪后本页会自动加载；也可点顶栏「刷新」重试。",
                ];
                let font = theme::text_font(14.7);
                let line_h = 22.0_f32;
                let total = lines.len() as f32 * line_h;
                let mut y = rect.center().y - total / 2.0 + line_h / 2.0;
                for line in lines {
                    if !line.is_empty() {
                        p.text(
                            egui::pos2(rect.center().x, y),
                            egui::Align2::CENTER_CENTER,
                            line,
                            font.clone(),
                            theme::FAINT,
                        );
                    }
                    y += line_h;
                }
            } else if show_fail {
                let lines = [
                    fail_text.as_str(),
                    "",
                    "请确认 mb.dll 位于程序目录后，点击右上角「刷新」重试。",
                ];
                let font = theme::text_font(14.0);
                let line_h = 22.0_f32;
                let total = lines.len() as f32 * line_h;
                let mut y = rect.center().y - total / 2.0 + line_h / 2.0;
                for (i, line) in lines.iter().enumerate() {
                    if !line.is_empty() {
                        p.text(
                            egui::pos2(rect.center().x, y),
                            egui::Align2::CENTER_CENTER,
                            *line,
                            font.clone(),
                            if i == 0 { theme::WARN } else { theme::FAINT },
                        );
                    }
                    y += line_h;
                }
            } else if show_offline || probing {
                if probing {
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "正在连接 WebUI 服务…",
                        theme::text_font(13.5),
                        theme::FAINT,
                    );
                }
            } else if let Some(tid) = tex_id {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                p.image(tid, img_rect, uv, egui::Color32::WHITE);
            } else {
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "正在加载 WebUI…",
                    theme::text_font(13.5),
                    theme::FAINT,
                );
            }
        });

        // ---- 输入转发（鼠标/滚轮/键盘 → miniblink 离屏视图） ----
        if view != 0 && online && !show_offline && !show_fail {
            let mut inp = WebUiInput {
                buttons: self.webui_buttons,
                hover: self.webui_hover,
                focused: self.webui_focused,
                wheel_acc: self.webui_wheel_acc,
                mods: self.webui_mods,
            };
            let body_id = ui.make_persistent_id("webui_body");
            webui_input(ui, body_rect, ppp, view, body_id, &mut inp);
            self.webui_buttons = inp.buttons;
            self.webui_hover = inp.hover;
            self.webui_focused = inp.focused;
            self.webui_wheel_acc = inp.wheel_acc;
            self.webui_mods = inp.mods;
        } else if self.webui_focused {
            crate::miniblink::kill_focus(view);
            self.webui_focused = false;
            self.webui_buttons = 0;
            self.webui_hover = false;
            self.webui_wheel_acc = 0.0;
            self.webui_mods = 0;
        }

        if refresh {
            self.webui_reload_click();
            ui.ctx().request_repaint();
        }
        if open_browser {
            let mut target = format!("http://{}:{}/", up_host, self.port);
            if up_host.eq_ignore_ascii_case(DEFAULT_LISTEN_HOST) && !lan.is_empty() {
                target = lan.clone();
            }
            if let Err(e) = open_web(&target, &self.settings.web_open_mode) {
                self.dialog("打开 WebUI", &format!("启动浏览器失败：{}", e));
            }
        }
        if lan_click {
            if lan.is_empty() {
                self.dialog("局域网地址", "未检测到局域网 IP。");
            } else {
                ui.ctx().copy_text(lan.clone());
                self.dialog(
                    "局域网地址",
                    &format!(
                        "已复制：{}\n\n在同一局域网的设备浏览器打开此地址即可访问 WebUI。\n若引擎设置了 API 密钥，API 请求需带 Authorization 头。",
                        lan
                    ),
                );
            }
        }
    }

    // ---------------- 内置对话 ----------------

    pub fn ui_chat(&mut self, ui: &mut egui::Ui) {
        if self.convs.is_empty() {
            self.new_conversation();
        }
        if self.active_conv >= self.convs.len() {
            self.active_conv = self.convs.len() - 1;
        }
        let mut mode_changed = false;
        let mut params_changed = false;
        let mut send = false;
        let mut stop = false;
        let mut export = false;
        let mut api = false;
        let mut toggle_params = false;
        let mut toggle_shell = false;
        let mut attach = false;
        let mut pending_mode: Option<ChatMode> = None;
        let mut ask_answer: Option<(Vec<String>, String)> = None;
        // 预加载对话图片纹理
        {
            let urls: Vec<String> = self.convs[self.active_conv].messages.iter().flat_map(|m| m.images.iter().cloned()).collect();
            for u in urls {
                if !self.img_tex.contains_key(&u) {
                    if let Some(tex) = load_data_url_texture(ui.ctx(), &u) {
                        self.img_tex.insert(u, tex);
                    }
                }
            }
        }

        // ===== 顶栏（高 56，Inset 底）=====
        let title_now = truncate_chars(&self.convs[self.active_conv].title, 12);
        let model_now = self.chat_ui.model.clone();
        egui::Frame::new()
            .fill(theme::INSET)
            .inner_margin(egui::Margin {
                left: 14,
                right: 12,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(56.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(148.0, 56.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.add_space(5.0);
                            ui.label(RichText::new(&title_now).font(theme::bold_font(16.0)).color(theme::TEXT));
                            ui.add_space(4.0);
                            let sub = if self.chat_sending { "生成中…".to_string() } else { format!("模型 {}", model_now) };
                            ui.label(RichText::new(sub).size(11.3).color(theme::FAINT));
                        },
                    );
                    ui.add_space(6.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(200.0, 56.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for mode in [ChatMode::Chat, ChatMode::Plan, ChatMode::Execute] {
                                let selected = self.chat_ui.mode == mode;
                                let kind = if selected { theme::Btn::Primary } else { theme::Btn::Normal };
                                if theme::button(ui, mode.label(), kind, true, 0.0, 28.0).clicked() && !selected {
                                    pending_mode = Some(mode);
                                }
                            }
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if theme::button(ui, "导出", theme::Btn::Ghost, true, 0.0, 28.0).clicked() {
                            export = true;
                        }
                        if theme::button(ui, "API", theme::Btn::Ghost, true, 0.0, 28.0).clicked() {
                            api = true;
                        }
                        if theme::button(ui, "参数", theme::Btn::Ghost, true, 0.0, 28.0).clicked() {
                            toggle_params = true;
                        }
                    });
                });
            });

        // ===== 参数条（默认折叠，高 40）=====
        if self.show_chat_params {
            egui::Frame::new()
                .fill(theme::INSET)
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 12,
                    top: 4,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    ui.set_min_height(32.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        ui.label(RichText::new("温度").size(12.0).color(theme::MUTED));
                        if theme::num_edit(ui, 62.0, |ui| {
                            ui.add(egui::DragValue::new(&mut self.chat_ui.temperature).range(0.0..=2.0).speed(0.05).fixed_decimals(2))
                        })
                        .changed()
                        {
                            params_changed = true;
                        }
                        ui.label(RichText::new("top-p").size(12.0).color(theme::MUTED));
                        if theme::num_edit(ui, 62.0, |ui| {
                            ui.add(egui::DragValue::new(&mut self.chat_ui.top_p).range(0.01..=1.0).speed(0.05).fixed_decimals(2))
                        })
                        .changed()
                        {
                            params_changed = true;
                        }
                        ui.label(RichText::new("最大 tokens").size(12.0).color(theme::MUTED));
                        if theme::num_edit(ui, 80.0, |ui| {
                            ui.add(egui::DragValue::new(&mut self.chat_ui.max_tokens).range(0..=131072).speed(256))
                        })
                        .changed()
                        {
                            params_changed = true;
                        }
                        ui.label(RichText::new("Shell").size(12.0).color(theme::MUTED));
                        let mut shell_idx = if self.chat_ui.shell == "powershell" { 1usize } else { 0usize };
                        if widgets::dropdown(ui, "chat_shell", &mut shell_idx, &["cmd", "PowerShell"], 112.0, 26.0, true) {
                            self.chat_ui.shell = if shell_idx == 1 { "powershell".into() } else { "cmd".into() };
                            params_changed = true;
                        }
                        ui.add_space(4.0);
                        if theme::checkbox(ui, &mut self.chat_ui.stream, "流式").changed() {
                            params_changed = true;
                        }
                    });
                });
        }

        // ===== 消息区 =====
        let msg_h = (ui.available_height() - 44.0 - 128.0).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("chat_msgs")
            .max_height(msg_h)
            .min_scrolled_height(msg_h)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let conv = &mut self.convs[self.active_conv];
                if conv.messages.is_empty() {
                    let w = (ui.available_width() - 28.0 - 12.0).max(160.0);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 170.0), egui::Sense::hover());
                    let p = ui.painter_at(rect);
                    let cy = rect.top() + 12.0 + 52.0;
                    let cx = rect.left() + 14.0 + w / 2.0;
                    p.circle_filled(egui::pos2(cx, cy), 23.0, theme::with_alpha(theme::ACCENT, 40));
                    p.circle_stroke(
                        egui::pos2(cx, cy),
                        23.0,
                        egui::Stroke::new(1.2_f32, theme::with_alpha(theme::ACCENT, 160)),
                    );
                    p.text(egui::pos2(cx, cy), egui::Align2::CENTER_CENTER, "B", theme::bold_font(20.0), theme::ACCENT);
                    p.text(
                        egui::pos2(rect.left() + 14.0 + w / 2.0, cy + 49.0),
                        egui::Align2::CENTER_CENTER,
                        "开始新的对话",
                        theme::bold_font(18.0),
                        theme::TEXT,
                    );
                    let desc_font = egui::FontId::proportional(11.0);
                    let desc = "可切换 聊天 / 计划 / 执行 模式；执行模式可使用 Read、Write、Bash、AUK 工具";
                    let dw = p.layout_no_wrap(desc.to_string(), desc_font.clone(), theme::MUTED).size().x;
                    if dw <= w {
                        p.text(
                            egui::pos2(rect.left() + 14.0 + w / 2.0, cy + 74.0),
                            egui::Align2::CENTER_CENTER,
                            desc,
                            desc_font,
                            theme::MUTED,
                        );
                    } else {
                        let galley = p.layout(desc.to_string(), desc_font, theme::MUTED, w);
                        p.galley(egui::pos2(rect.left() + 14.0, cy + 66.0), galley, theme::MUTED);
                    }
                } else {
                    let mut prev_assistant = false;
                    let n = conv.messages.len();
                    for mi in 0..n {
                        let role = conv.messages[mi].role.clone();
                        if role == "notice" {
                            let text = conv.messages[mi].content.clone();
                            let c = if text.starts_with("请求失败") { theme::ERR } else { theme::FAINT };
                            ui.add_space(2.0);
                            egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    left: 14,
                                    right: 14,
                                    top: 0,
                                    bottom: 0,
                                })
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(c)).wrap());
                                });
                            ui.add_space(10.0);
                            prev_assistant = false;
                        } else if role == "user" {
                            let text = conv.messages[mi].content.clone();
                            let imgs = conv.messages[mi].images.clone();
                            ui.add_space(4.0);
                            if imgs.is_empty() {
                                paint_user_bubble(ui, &text);
                            } else {
                                paint_user_bubble_img(ui, &text, &imgs, &self.img_tex);
                            }
                            prev_assistant = false;
                        } else if role == "tool" {
                            prev_assistant = false;
                        } else if role == "assistant" {
                            let m = &mut conv.messages[mi];
                            let show_header = !prev_assistant;
                            let mode = m.mode.clone();
                            let streaming = m.streaming;
                            let reasoning = m.reasoning.clone();
                            let think_ms = m.think_ms;
                            let content = m.content.clone();
                            paint_assistant_header(ui, &mode, streaming, show_header);
                            if !reasoning.trim().is_empty() {
                                paint_reasoning(ui, mi, &reasoning, streaming && content.is_empty(), think_ms);
                            }
                            if !content.is_empty() {
                                egui::Frame::new()
                                    .inner_margin(egui::Margin {
                                        left: 48,
                                        right: 14,
                                        top: 0,
                                        bottom: 0,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        crate::markdown::render(ui, &content);
                                    });
                            } else if streaming && reasoning.trim().is_empty() {
                                egui::Frame::new()
                                    .inner_margin(egui::Margin {
                                        left: 48,
                                        right: 14,
                                        top: 0,
                                        bottom: 0,
                                    })
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("思考中…").size(12.5).color(theme::MUTED));
                                    });
                            }
                            if !m.tool_calls.is_empty() {
                                let count = m.tool_calls.len();
                                egui::Frame::new()
                                    .inner_margin(egui::Margin {
                                        left: 48,
                                        right: 14,
                                        top: 6,
                                        bottom: 0,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 6.0;
                                        for ti in 0..count {
                                            paint_tool_card(ui, (mi, ti), &mut conv.messages[mi].tool_calls[ti]);
                                        }
                                    });
                            }
                            ui.add_space(10.0);
                            prev_assistant = true;
                        } else {
                            prev_assistant = false;
                        }
                    }
                    if let Some(st) = self.chat_ask.clone() {
                        let mut ask_ans: Option<(Vec<String>, String)> = None;
                        paint_ask_card(ui, &st, &mut self.chat_ask_custom, &mut ask_ans);
                        if let Some((sel, cus)) = ask_ans {
                            ask_answer = Some((sel, cus));
                        }
                    }
                    ui.add_space(6.0);
                }
            });

        // ===== 统计条（高 44，左右 14 边距）=====
        let turn_line = self.chat_turn_line.clone();
        let session_line = self.chat_session_line.clone();
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 14,
                right: 14,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::hover());
                let p = ui.painter_at(rect);
                let card = egui::Rect::from_min_max(
                    egui::pos2(rect.left(), rect.top() + 1.0),
                    egui::pos2(rect.right() - 1.0, rect.bottom() - 2.0),
                );
                p.rect(card, 6.0, theme::INSET, egui::Stroke::new(1.0_f32, theme::LINE), egui::StrokeKind::Inside);
                let font1 = egui::FontId::proportional(11.3);
                let t1 = ellipsize_text(&p, &turn_line, &font1, card.width() - 24.0);
                p.text(
                    egui::pos2(card.left() + 12.0, card.top() + 11.0),
                    egui::Align2::LEFT_CENTER,
                    t1,
                    font1,
                    theme::TEXT,
                );
                let font2 = egui::FontId::proportional(11.0);
                let t2 = ellipsize_text(&p, &session_line, &font2, card.width() - 24.0);
                p.text(
                    egui::pos2(card.left() + 12.0, card.top() + 28.5),
                    egui::Align2::LEFT_CENTER,
                    t2,
                    font2,
                    theme::FAINT,
                );
            });

        // ===== 输入区（高 128）=====
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 14,
                right: 14,
                top: 4,
                bottom: 10,
            })
            .show(ui, |ui| {
                theme::card(
                    ui,
                    egui::Margin {
                        left: 12,
                        right: 12,
                        top: 8,
                        bottom: 8,
                    },
                    |ui| {
                        let te = egui::TextEdit::multiline(&mut self.chat_input)
                            .frame(false)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3)
                            .font(egui::FontId::proportional(13.3))
                            .margin(egui::Margin::same(0))
                            .hint_text(RichText::new("输入消息，Ctrl+Enter 发送").size(12.0).color(theme::FAINT));
                        let resp = ui.add(te);
                        if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.ctrl) {
                            send = true;
                        }
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if theme::button(ui, "＋ 图片", theme::Btn::Ghost, true, 0.0, 28.0).clicked() {
                                attach = true;
                            }
                            if !self.chat_pending_images.is_empty() {
                                ui.label(
                                    RichText::new(format!("已附加 {} 张图片", self.chat_pending_images.len()))
                                        .size(11.5)
                                        .color(theme::ACCENT),
                                );
                            }
                            let shell_label = format!(
                                "Bash: {}",
                                if self.chat_ui.shell == "powershell" { "powershell" } else { "cmd" }
                            );
                            if theme::button(ui, &shell_label, theme::Btn::Ghost, true, 0.0, 28.0).clicked() {
                                toggle_shell = true;
                            }
                            if self.chat_sending && !self.chat_status.is_empty() {
                                ui.label(RichText::new(&self.chat_status).size(11.5).color(theme::FAINT));
                            } else {
                                ui.label(RichText::new(self.chat_ui.mode.desc()).size(11.5).color(theme::FAINT));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if self.chat_sending {
                                    if theme::button(ui, "停止", theme::Btn::Danger, true, 96.0, 30.0).clicked() {
                                        stop = true;
                                    }
                                } else if theme::button(ui, "发送", theme::Btn::Primary, true, 96.0, 30.0).clicked() {
                                    send = true;
                                }
                            });
                        });
                    },
                );
            });

        // ===== 应用动作 =====
        if let Some(m) = pending_mode {
            self.chat_ui.mode = m;
            mode_changed = true;
        }
        if toggle_params {
            self.show_chat_params = !self.show_chat_params;
        }
        if toggle_shell {
            self.chat_ui.shell = if self.chat_ui.shell == "powershell" { "cmd".into() } else { "powershell".into() };
            params_changed = true;
        }
        if export {
            self.export_chat();
        }
        if api {
            let url = format!("{}/v1/chat/completions", self.base_url());
            let model = if self.chat_ui.model.trim().is_empty() { "basalt".to_string() } else { self.chat_ui.model.trim().to_string() };
            self.api_dialog_text = api_samples(&url, &model);
            self.api_dialog = true;
        }
        if attach {
            if let Some(files) = rfd::FileDialog::new()
                .add_filter("图片 (*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif)", &["png", "jpg", "jpeg", "webp", "bmp", "gif"])
                .add_filter("所有文件 (*.*)", &["*"])
                .set_title("附加图片（多模态）")
                .pick_files()
            {
                for f in files {
                    let path = f.to_string_lossy().to_string();
                    match std::fs::read(&f) {
                        Ok(bytes) => {
                            if bytes.len() > 8 * 1024 * 1024 {
                                self.dialog("提示", &format!("图片过大（>8MB）： {}", path));
                                continue;
                            }
                            self.chat_pending_images.push(image_data_url(&path, &bytes));
                        }
                        Err(e) => {
                            self.dialog("提示", &format!("读取图片失败：{}", e));
                        }
                    }
                }
            }
        }
        if mode_changed {
            self.persist_chat();
        }
        if params_changed {
            self.chat_ui.save(&mut self.store);
            let _ = self.store.save();
        }
        if let Some((sel, cus)) = ask_answer {
            self.answer_ask(sel, cus);
        }
        if send && !self.chat_sending {
            self.send_chat();
        }
        if stop {
            self.stop_chat();
        }
        // API 示例窗口
        if self.api_dialog {
            let mut open = self.api_dialog;
            let mut copy = false;
            let mut close = false;
            egui::Window::new("API 调用示例")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([760.0, 540.0])
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ui.ctx(), |ui| {
                    ui.label(RichText::new("把下面的命令直接粘到终端即可调用当前服务器：").size(12.0).color(theme::FAINT));
                    ui.add_space(4.0);
                    egui::ScrollArea::both().id_salt("api_samples").max_height(400.0).auto_shrink([false, false]).show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(self.api_dialog_text.clone()).monospace().size(11.5).color(theme::TEXT),
                            )
                            .selectable(true),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if theme::button(ui, "复制全部", theme::Btn::Normal, true, 0.0, 30.0).clicked() {
                            copy = true;
                        }
                        if theme::button(ui, "关闭", theme::Btn::Normal, true, 0.0, 30.0).clicked() {
                            close = true;
                        }
                    });
                });
            if copy {
                ui.ctx().copy_text(self.api_dialog_text.clone());
                self.dialog("API 示例", "已复制到剪贴板。");
            }
            if close {
                open = false;
            }
            self.api_dialog = open;
        }
    }

    pub fn export_chat(&mut self) {
        if self.convs.is_empty() {
            return;
        }
        let conv = &self.convs[self.active_conv];
        if conv.messages.is_empty() {
            self.dialog("提示", "当前没有对话内容。");
            return;
        }
        let (y, mo, d, h, mi, _s) = crate::selfcheck::local_now();
        let default_name = format!("basalt-chat-{:04}{:02}{:02}-{:02}{:02}.md", y, mo, d, h, mi);
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Markdown", &["md"])
            .add_filter("文本文件", &["txt"])
            .set_file_name(&default_name)
            .save_file()
        else {
            return;
        };
        let mut sb = String::new();
        sb.push_str(&format!("# Basalt 对话 {:04}-{:02}-{:02} {:02}:{:02}\n\n", y, mo, d, h, mi));
        if !self.chat_ui.system_prompt.trim().is_empty() {
            sb.push_str("## 系统提示词\n\n");
            sb.push_str(self.chat_ui.system_prompt.trim());
            sb.push_str("\n\n");
        }
        for m in &conv.messages {
            if m.is_notice() {
                continue;
            }
            if m.role == "user" {
                sb.push_str("## 你\n\n");
            } else if m.role == "tool" {
                sb.push_str(&format!("### 工具结果（{}）\n\n", if m.tool_name.is_empty() { "tool" } else { &m.tool_name }));
            } else {
                sb.push_str("## Basalt\n\n");
            }
            sb.push_str(&m.content);
            sb.push_str("\n\n");
        }
        match std::fs::write(&path, sb.as_bytes()) {
            Ok(_) => {
                self.chat_status = format!("已导出：{}", path.display());
            }
            Err(e) => {
                self.dialog("提示", &format!("导出失败：{}", e));
            }
        }
    }

    // ---------------- 运行环境检测 ----------------


    pub fn ui_check(&mut self, ui: &mut egui::Ui) {
        let mut recheck = false;
        let mut repair = false;
        let mut go_install = false;
        let mut go_models = false;
        let mut go_launch = false;

        let w = ui.available_width();
        let h = ui.available_height();
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let top_h = 86.0_f32;
        let bottom_h = 48.0_f32;
        let list_h = (h - top_h - bottom_h).max(80.0);

        // ---- 顶部结论卡（高 86） ----
        ui.allocate_ui_with_layout(egui::vec2(w, top_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            theme::card(ui, egui::Margin { left: 18, right: 12, top: 12, bottom: 6 }, |ui| {
                ui.set_min_height((top_h - 18.0).max(10.0));
                let cw = ui.available_width();
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(cw, 30.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| match &self.report {
                        Some(r) => {
                            let c = theme::status_color(r.overall());
                            ui.label(RichText::new("自检结论：").size(16.0).strong().color(theme::TEXT));
                            ui.label(RichText::new(r.status_text()).size(16.0).strong().color(c));
                        }
                        None => {
                            if self.check_running {
                                ui.label(RichText::new("正在检测运行环境…").size(16.0).strong().color(theme::TEXT));
                            } else {
                                ui.label(RichText::new("尚未检测").size(16.0).strong().color(theme::TEXT));
                            }
                        }
                    },
                );
                let detail = match &self.report {
                    Some(r) => {
                        let (mut pass, mut warn, mut fail) = (0, 0, 0);
                        for it in &r.items {
                            match it.status {
                                CheckStatus::Pass => pass += 1,
                                CheckStatus::Warn => warn += 1,
                                CheckStatus::Fail => fail += 1,
                                _ => {}
                            }
                        }
                        format!(
                            "通过 {} 项，警告 {} 项，失败 {} 项。启动器本体不含 Basalt，引擎与模型都需下载。",
                            pass, warn, fail
                        )
                    }
                    None => {
                        if self.check_running {
                            "检测期间可以切换到其他页面，结果会自动更新。".to_string()
                        } else {
                            "启动器会检查 Windows 版本、Blackwell GPU、驱动、显存、内存、CUDA/cuBLAS、运行库和下载源。".to_string()
                        }
                    }
                };
                ui.add(egui::Label::new(RichText::new(detail).size(12.5).color(theme::TEXT)).wrap());
            });
        });

        // ---- 检查项列表（自绘表格：状态胶囊 + 圆角选中行） ----
        ui.allocate_ui_with_layout(egui::vec2(w, list_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 10, right: 10, top: 8, bottom: 6 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let tw = ui.available_width();
                    let th = ui.available_height();
                    let items = self.report.as_ref().map(|r| r.items.clone()).unwrap_or_default();
                    let rows: Vec<Vec<widgets::Cell>> = items
                        .iter()
                        .map(|it| {
                            let c = theme::status_color(it.status);
                            vec![
                                widgets::Cell::Pill(theme::status_tag(it.status).to_string(), c),
                                widgets::Cell::Tone(it.title.clone(), c),
                                widgets::Cell::Tone(it.detail.clone(), c),
                            ]
                        })
                        .collect();
                    let sel_id = ui.make_persistent_id("check_sel_row");
                    let selected = ui
                        .data(|d| d.get_temp::<usize>(sel_id))
                        .filter(|i| *i < rows.len());
                    let empty = if self.check_running {
                        widgets::Empty::loading(
                            "正在检测运行环境…",
                            "检测期间可以切换到其他页面，结果会自动更新。",
                        )
                    } else {
                        widgets::Empty::new("尚未检测", "点击右下角「重新检测」开始检查运行环境。")
                    };
                    let tresp = widgets::table(
                        ui,
                        "check_list",
                        tw,
                        th,
                        &[
                            widgets::col("状态", 78.0, false),
                            widgets::col("项目", 190.0, false),
                            widgets::col("详情", 0.0, false),
                        ],
                        &rows,
                        selected,
                        widgets::TableOpts::default().row_h(30.0).empty(empty),
                    );
                    if let Some(i) = tresp.clicked {
                        ui.data_mut(|d| d.insert_temp(sel_id, i));
                    }
                });
        });

        // ---- 底部按钮行（高 48，右对齐） ----
        ui.allocate_ui_with_layout(egui::vec2(w, bottom_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 6, right: 6, top: 8, bottom: 6 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 34.0),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let mk = |ui: &mut egui::Ui, text: &str, kind: theme::Btn, enabled: bool| -> egui::Response {
                                let tw = ui.fonts(|f| {
                                    f.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.5), theme::TEXT)
                                        .size()
                                        .x
                                });
                                theme::button(ui, text, kind, enabled, tw + 16.0, 28.0)
                            };
                            if mk(ui, "重新检测", theme::Btn::Primary, !self.check_running).clicked() {
                                recheck = true;
                            }
                            if mk(ui, "去一键安装", theme::Btn::Normal, true).clicked() {
                                go_install = true;
                            }
                            if mk(ui, "去模型下载", theme::Btn::Normal, true).clicked() {
                                go_models = true;
                            }
                            if mk(ui, "去启动参数", theme::Btn::Normal, true).clicked() {
                                go_launch = true;
                            }
                            if mk(ui, "一键修复", theme::Btn::Normal, true).clicked() {
                                repair = true;
                            }
                        },
                    );
                });
        });

        if recheck {
            self.start_selfcheck();
        }
        if repair {
            self.page = Page::Download;
            self.refresh_versions();
            self.confirm_title = "一键修复".into();
            self.confirm_text =
                "一键修复会重新检测并补齐缺失的组件（引擎、Python 环境、cuBLAS、VC++ 运行库）。\n继续？".into();
            self.confirm_action = "repair".into();
        }
        if go_install {
            self.page = Page::Download;
        }
        if go_models {
            self.page = Page::ModelList;
            self.refresh_models();
        }
        if go_launch {
            self.page = Page::Launch;
        }
    }

}

// ---------------- WebUI 离屏输入转发 ----------------

pub(crate) struct WebUiInput {
    pub buttons: u32,
    pub hover: bool,
    pub focused: bool,
    pub wheel_acc: f32,
    pub mods: u32,
}

fn webui_mod_flags(m: &egui::Modifiers) -> u32 {
    let mut f = 0u32;
    if m.shift {
        f |= crate::miniblink::MB_SHIFT;
    }
    if m.ctrl || m.command {
        f |= crate::miniblink::MB_CONTROL;
    }
    f
}

fn webui_px(rect: egui::Rect, ppp: f32, pos: egui::Pos2) -> (i32, i32) {
    (
        ((pos.x - rect.min.x) * ppp).round() as i32,
        ((pos.y - rect.min.y) * ppp).round() as i32,
    )
}

fn webui_vk(key: egui::Key) -> u32 {
    use egui::Key::*;
    match key {
        ArrowDown => return 0x28,
        ArrowLeft => return 0x25,
        ArrowRight => return 0x27,
        ArrowUp => return 0x26,
        Escape => return 0x1B,
        Tab => return 0x09,
        Backspace => return 0x08,
        Enter => return 0x0D,
        Space => return 0x20,
        Insert => return 0x2D,
        Delete => return 0x2E,
        Home => return 0x24,
        End => return 0x23,
        PageUp => return 0x21,
        PageDown => return 0x22,
        Minus => return 0xBD,
        Period => return 0xBE,
        Plus => return 0xBB,
        Equals => return 0xBB,
        Comma => return 0xBC,
        Slash => return 0xBF,
        Backslash => return 0xDC,
        Semicolon => return 0xBA,
        Quote => return 0xDE,
        OpenBracket => return 0xDB,
        CloseBracket => return 0xDD,
        Backtick => return 0xC0,
        Pipe => return 0xDC,
        Colon => return 0xBA,
        Questionmark => return 0xBF,
        Exclamationmark => return 0x31,
        OpenCurlyBracket => return 0xDB,
        CloseCurlyBracket => return 0xDD,
        _ => {}
    }
    let name = key.name();
    let bytes = name.as_bytes();
    if bytes.len() == 1 {
        let c = bytes[0];
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return c as u32;
        }
    }
    if let Some(rest) = name.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return 0x6F + n;
            }
        }
    }
    0
}

fn webui_cursor_icon(ct: i32) -> egui::CursorIcon {
    use egui::CursorIcon as C;
    match ct {
        1 => C::Crosshair,
        2 => C::PointingHand,
        3 => C::Text,
        4 => C::Wait,
        5 => C::Help,
        6 => C::ResizeEast,
        7 => C::ResizeNorth,
        8 => C::ResizeNorthEast,
        9 => C::ResizeNorthWest,
        10 => C::ResizeSouth,
        11 => C::ResizeSouthEast,
        12 => C::ResizeSouthWest,
        13 => C::ResizeWest,
        14 => C::ResizeVertical,
        15 => C::ResizeHorizontal,
        16 => C::ResizeNeSw,
        17 => C::ResizeNwSe,
        18 => C::ResizeColumn,
        19 => C::ResizeRow,
        20 | 29 => C::Move,
        21..=28 => C::Move,
        30 => C::VerticalText,
        31 => C::Cell,
        32 => C::ContextMenu,
        33 => C::Alias,
        34 => C::Progress,
        35 => C::NoDrop,
        36 => C::Copy,
        37 => C::None,
        38 => C::NotAllowed,
        39 => C::ZoomIn,
        40 => C::ZoomOut,
        41 => C::Grab,
        42 => C::Grabbing,
        _ => C::Default,
    }
}

fn webui_input(ui: &mut egui::Ui, rect: egui::Rect, ppp: f32, view: isize, id: egui::Id, st: &mut WebUiInput) {
    use crate::miniblink as mb;
    let resp = ui.interact(rect, id, egui::Sense::click_and_drag());

    // 焦点同步：egui 焦点丢失 / 点击别处时通知内核
    let has_focus = ui.memory(|m| m.has_focus(id));
    if st.focused && (!has_focus || resp.clicked_elsewhere()) {
        if resp.clicked_elsewhere() {
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        mb::kill_focus(view);
        st.focused = false;
        st.buttons = 0;
    } else if has_focus && !st.focused {
        mb::set_focus(view);
        st.focused = true;
    }

    if resp.hovered() {
        let ct = mb::cursor_type(view);
        ui.ctx().set_cursor_icon(webui_cursor_icon(ct));
    }

    // 修饰键状态同步（Ctrl/Shift 的按下与抬起，供内核处理快捷键与选区）
    let cur_mods = ui.input(|i| i.modifiers);
    let cur_flags = webui_mod_flags(&cur_mods);
    if st.focused {
        let ctrl = mb::MB_CONTROL;
        let shift = mb::MB_SHIFT;
        if (cur_flags & ctrl) != (st.mods & ctrl) {
            if cur_flags & ctrl != 0 {
                mb::fire_key_down(view, 0x11, 0, false);
            } else {
                mb::fire_key_up(view, 0x11, 0, false);
            }
        }
        if (cur_flags & shift) != (st.mods & shift) {
            if cur_flags & shift != 0 {
                mb::fire_key_down(view, 0x10, 0, false);
            } else {
                mb::fire_key_up(view, 0x10, 0, false);
            }
        }
    }
    st.mods = cur_flags;

    let events: Vec<egui::Event> = ui.input(|i| i.events.clone());
    let mut last_pos: Option<egui::Pos2> = None;
    for ev in &events {
        match ev {
            egui::Event::PointerMoved(pos) => {
                last_pos = Some(*pos);
                let inside = rect.contains(*pos);
                if inside {
                    st.hover = true;
                    let (x, y) = webui_px(rect, ppp, *pos);
                    mb::fire_mouse(view, mb::WM_MOUSEMOVE, x, y, st.buttons | cur_flags);
                } else if st.buttons != 0 {
                    let (x, y) = webui_px(rect, ppp, *pos);
                    mb::fire_mouse(view, mb::WM_MOUSEMOVE, x, y, st.buttons | cur_flags);
                } else if st.hover {
                    st.hover = false;
                    mb::fire_mouse(view, mb::WM_MOUSELEAVE, -1, -1, 0);
                }
            }
            egui::Event::PointerGone => {
                if st.hover || st.buttons == 0 {
                    st.hover = false;
                    mb::fire_mouse(view, mb::WM_MOUSELEAVE, -1, -1, 0);
                }
            }
            egui::Event::PointerButton { pos, button, pressed, modifiers } => {
                let inside = rect.contains(*pos);
                let (x, y) = webui_px(rect, ppp, *pos);
                let mf = webui_mod_flags(modifiers);
                let (bit, down_msg, up_msg, dbl_msg) = match button {
                    egui::PointerButton::Primary => {
                        (mb::MB_LBUTTON, mb::WM_LBUTTONDOWN, mb::WM_LBUTTONUP, mb::WM_LBUTTONDBLCLK)
                    }
                    egui::PointerButton::Secondary => {
                        (mb::MB_RBUTTON, mb::WM_RBUTTONDOWN, mb::WM_RBUTTONUP, mb::WM_RBUTTONDBLCLK)
                    }
                    egui::PointerButton::Middle => {
                        (mb::MB_MBUTTON, mb::WM_MBUTTONDOWN, mb::WM_MBUTTONUP, mb::WM_MBUTTONDBLCLK)
                    }
                    _ => continue,
                };
                if *pressed {
                    if inside {
                        if !st.focused {
                            ui.memory_mut(|m| m.request_focus(id));
                            mb::set_focus(view);
                            st.focused = true;
                        }
                        st.hover = true;
                        let dbl = *button == egui::PointerButton::Primary
                            && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
                        let msg = if dbl { dbl_msg } else { down_msg };
                        st.buttons |= bit;
                        mb::fire_mouse(view, msg, x, y, st.buttons | mf);
                    }
                } else if (st.buttons & bit) != 0 {
                    st.buttons &= !bit;
                    mb::fire_mouse(view, up_msg, x, y, st.buttons | mf);
                    if *button == egui::PointerButton::Secondary && inside {
                        mb::fire_context_menu(view, x, y, st.buttons | mf);
                    }
                }
            }
            egui::Event::MouseWheel { unit, delta, modifiers } => {
                let pos = last_pos.or_else(|| ui.input(|i| i.pointer.hover_pos()));
                if let Some(pos) = pos {
                    if rect.contains(pos) {
                        let dy = match unit {
                            egui::MouseWheelUnit::Point => delta.y,
                            egui::MouseWheelUnit::Line => delta.y * 48.0,
                            egui::MouseWheelUnit::Page => delta.y * 480.0,
                        };
                        st.wheel_acc += dy;
                        let notches = (st.wheel_acc / 48.0).trunc();
                        if notches.abs() >= 1.0 {
                            st.wheel_acc -= notches * 48.0;
                            let (x, y) = webui_px(rect, ppp, pos);
                            mb::fire_wheel(view, x, y, (notches as i32) * 120, webui_mod_flags(modifiers));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // 键盘：仅在 WebUI 聚焦时消费并转发，避免触发启动器自身快捷键
    if st.focused {
        let mut keys: Vec<egui::Event> = Vec::new();
        ui.input_mut(|i| {
            let mut keep = Vec::with_capacity(i.events.len());
            for e in i.events.drain(..) {
                match &e {
                    egui::Event::Key { .. }
                    | egui::Event::Text(_)
                    | egui::Event::Paste(_)
                    | egui::Event::Copy
                    | egui::Event::Cut
                    | egui::Event::Ime(_) => keys.push(e),
                    _ => keep.push(e),
                }
            }
            i.events = keep;
        });
        for ev in keys {
            match ev {
                egui::Event::Key { key, pressed, repeat, .. } => {
                    let vk = webui_vk(key);
                    if vk == 0 {
                        continue;
                    }
                    let flags = if repeat { mb::MB_REPEAT } else { 0 };
                    if pressed {
                        mb::fire_key_down(view, vk, flags, false);
                        let ch = match key {
                            egui::Key::Enter => Some(0x0D),
                            egui::Key::Backspace => Some(0x08),
                            egui::Key::Tab => Some(0x09),
                            egui::Key::Escape => Some(0x1B),
                            _ => None,
                        };
                        if let Some(c) = ch {
                            if !repeat {
                                mb::fire_key_press(view, c, 0, false);
                            }
                        }
                    } else {
                        mb::fire_key_up(view, vk, flags, false);
                    }
                }
                egui::Event::Text(s) => {
                    for u in s.encode_utf16() {
                        mb::fire_key_press(view, u as u32, 0, false);
                    }
                }
                egui::Event::Copy => {
                    // egui-winit 会把 Ctrl+C 转成 Event::Copy 并吞掉原始按键，
                    // 这里按 miniblink 协议调用编辑接口，让内核把选区写入系统剪贴板
                    mb::editor_copy(view);
                }
                egui::Event::Cut => {
                    mb::editor_cut(view);
                }
                egui::Event::Paste(_) => {
                    mb::editor_paste(view);
                }
                egui::Event::Ime(egui::ImeEvent::Commit(s)) => {
                    for u in s.encode_utf16() {
                        mb::fire_key_press(view, u as u32, 0, false);
                    }
                }
                _ => {}
            }
        }
    }
}



// ---------------- Markdown 渲染自测样例 ----------------

const MD_SAMPLE_1: &str = r##"## 标题与行内格式

段落支持**粗体**、*斜体*、***粗斜体***、~~删除线~~、`行内代码`与[链接](https://example.com)、裸链接 https://basalt.local/demo 。这是一段较长的中文文本用来测试自动换行时，**加粗文字与普通文字**能否像连续文本一样自然衔接、不会在行尾被生硬截断。

- 无序列表项
  - 嵌套子项 `code`
- 任务列表：
  - [x] 已完成项
  - [ ] 待办项

1. 有序第一项
2. 有序第二项

> 引用块：支持 **内联格式**、`代码` 与嵌套。
> > 二级引用内容
"##;

const MD_SAMPLE_2: &str = r##"### 表格与代码块

| 功能 | 状态 | 说明 |
|:-----|:----:|-----:|
| 表格 | 支持 | 列对齐 |
| 代码 | 高亮 | `rust` |

```rust
fn main() {
    let msg = "Hello, 玄武岩";
    println!("{}", msg);
}
```

```json
{"name": "basalt", "version": 1, "ready": true}
```

---
结束段落：**粗体**、`code`、[链接](https://example.com)。
"##;

const MD_SAMPLE_3: &str = r##"# 一级标题

#### 四级标题
###### 六级标题

Setext 标题
===

转义字符：\*不是斜体\*、\`不是代码\`；HTML：第一行<br>第二行；实体：&lt;tag&gt; &amp; 完成。

*斜体星号* 与 _下划线斜体_ 以及 __下划线粗体__ 和 ~~删除~~。

> 引用中的列表：
> - 项 A
> - 项 B

```bash
#!/bin/bash
for f in *.txt; do
  echo "file: $f"
done
```

```sql
SELECT id, name FROM users WHERE age >= 18 ORDER BY name DESC;
```
"##;

// ---------------- 下载与安装 ----------------

fn group_box(ui: &mut egui::Ui, title: &str, h: f32, add: impl FnOnce(&mut egui::Ui)) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
    {
        let p = ui.painter_at(rect);
        theme::paint_card_grad(&p, rect, 14.0, 0.5, true);
        p.circle_filled(egui::pos2(rect.left() + 16.5, rect.top() + 10.5), 2.5, theme::ACCENT);
        p.text(
            egui::pos2(rect.left() + 24.0, rect.top() + 11.0),
            egui::Align2::LEFT_CENTER,
            title,
            theme::bold_font(13.3),
            theme::TEXT,
        );
    }
    let content = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 10.0, rect.top() + 24.0),
        egui::pos2(rect.right() - 10.0, rect.bottom() - 4.0),
    );
    let mut cui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    cui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    add(&mut cui);
}

fn put_button(ui: &mut egui::Ui, rect: egui::Rect, text: &str, kind: theme::Btn, enabled: bool) -> egui::Response {
    let mut cui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    cui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    theme::button(&mut cui, text, kind, enabled, rect.width(), rect.height())
}

fn auto_button(ui: &mut egui::Ui, text: &str, kind: theme::Btn, enabled: bool, height: f32) -> egui::Response {
    let tw = ui.fonts(|f| {
        f.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.5), theme::TEXT)
            .size()
            .x
    });
    theme::button(ui, text, kind, enabled, tw + 16.0, height)
}

fn flat_progress_bar(p: &egui::Painter, rect: egui::Rect, frac: f32, running: bool, time: f32) {
    let h = 7.0_f32;
    let track = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + ((rect.height() - h) / 2.0).max(0.0)),
        egui::vec2((rect.width() - 1.0).max(2.0), h),
    );
    p.rect(
        track,
        3.5,
        theme::INSET,
        egui::Stroke::new(1.0_f32, theme::LINE),
        egui::StrokeKind::Inside,
    );
    let inner = track.shrink(1.5);
    if inner.width() <= 1.0 {
        return;
    }
    let f = frac.clamp(0.0, 1.0);
    if running && f <= 0.001 {
        // 不确定进度：往返扫动的光条
        let bw = (inner.width() * 0.30).max(18.0);
        let span = inner.width() + bw;
        let phase = (time * 0.85).fract();
        let x = inner.left() - bw + span * phase;
        let cp = p.with_clip_rect(inner);
        let seg = egui::Rect::from_min_size(egui::pos2(x, inner.top()), egui::vec2(bw, inner.height()));
        cp.rect_filled(seg, 2.5, theme::blend(theme::INSET, theme::ACCENT, 0.85));
        let hi = egui::Rect::from_min_size(
            egui::pos2(x + bw * 0.55, inner.top()),
            egui::vec2(bw * 0.45, inner.height()),
        );
        cp.rect_filled(hi, 2.5, theme::ACCENT_HOVER);
    } else if f > 0.0 {
        let fill_w = (inner.width() * f).max(3.0);
        let fill = egui::Rect::from_min_size(inner.min, egui::vec2(fill_w.min(inner.width()), inner.height()));
        p.rect_filled(fill, 2.5, theme::ACCENT);
        // 右端高亮收口
        let cap_w = fill_w.min(10.0);
        let cap = egui::Rect::from_min_size(
            egui::pos2(fill.right() - cap_w, fill.top()),
            egui::vec2(cap_w, fill.height()),
        );
        p.rect_filled(cap, 2.5, theme::ACCENT_HOVER);
        if running {
            // 流动高光
            let cp = p.with_clip_rect(fill);
            let bw = 22.0_f32.min(fill_w * 0.6).max(6.0);
            let x = fill.left() + (fill_w + bw) * (time * 0.9).fract() - bw;
            let band = egui::Rect::from_min_size(egui::pos2(x, fill.top()), egui::vec2(bw, fill.height()));
            cp.rect_filled(band, 2.5, Color32::from_rgba_unmultiplied(255, 255, 255, 46));
        }
    }
}

fn disabled_checkbox(ui: &mut egui::Ui, text: &str) {
    let font = theme::text_font(12.5);
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font.clone(), theme::FAINT));
    let w = 2.0 + 14.0 + 7.0 + galley.size().x + 2.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 22.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let box_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 2.0, rect.center().y - 7.0),
        egui::vec2(14.0, 14.0),
    );
    p.rect(
        box_rect.shrink(0.6),
        3.0,
        theme::INSET,
        egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
        egui::StrokeKind::Inside,
    );
    let pts = vec![
        egui::pos2(box_rect.left() + 3.0, box_rect.top() + 7.0),
        egui::pos2(box_rect.left() + 6.0, box_rect.top() + 10.0),
        egui::pos2(box_rect.left() + 11.0, box_rect.top() + 4.0),
    ];
    p.add(egui::Shape::line(pts, egui::Stroke::new(1.7_f32, theme::FAINT)));
    p.text(
        egui::pos2(box_rect.right() + 7.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        theme::FAINT,
    );
}

impl BasaltApp {
    pub fn ui_download(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width();
        let h = ui.available_height();
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let h_info = 128.0_f32;
        let h_steps = 132.0_f32;
        let h_ver = 146.0_f32;
        let h_bottom = 72.0_f32;
        let h_log = (h - h_info - h_steps - h_ver - h_bottom).max(80.0);

        let installed = self.settings.engine_installed();
        let engine_exe = self.settings.engine_exe();
        let venv = self.settings.venv_python();
        let uv = find_uv();
        let cublas = find_cublas_dir(&self.settings.root_dir);
        let vc = has_vc_runtime();
        let venv_ok = Path::new(&venv).is_file();
        let py_text = if venv_ok {
            format!(
                "引擎 .venv Python {}　uv={}",
                python_version(&venv),
                if uv.is_empty() { "未找到" } else { uv.as_str() }
            )
        } else if !uv.is_empty() {
            format!("uv 已找到：{}（安装时创建 Python 3.12 .venv）", uv)
        } else {
            "未找到 uv；一键安装会先下载 uv 和 Python 3.12".to_string()
        };
        let info_rows: Vec<(&str, String, Color32)> = vec![
            (
                "Basalt 引擎",
                if installed { format!("已安装：{}", engine_exe) } else { "未安装（需要从 GitHub 下载）".into() },
                if installed { theme::OK } else { theme::ERR },
            ),
            ("Python / uv", py_text, if venv_ok { theme::OK } else { theme::WARN }),
            (
                "CUDA / cuBLAS",
                if !cublas.is_empty() { format!("已找到：{}", cublas) } else { "未找到 cublas64_13.dll；一键安装会尝试从 PyPI 安装 cuBLAS".into() },
                if !cublas.is_empty() { theme::OK } else { theme::WARN },
            ),
            (
                "VC++ 运行库",
                if vc { "vcruntime140 / msvcp140 已安装".into() } else { "缺失；一键安装会下载 VC++ 2015-2022 运行库".into() },
                if vc { theme::OK } else { theme::WARN },
            ),
        ];
        let steps: Vec<Vec<widgets::Cell>> = self
            .inst_steps
            .iter()
            .map(|(name, state, detail)| {
                let pill = match state.as_str() {
                    "完成" => theme::OK,
                    "进行中" | "警告" => theme::WARN,
                    _ => theme::FAINT,
                };
                vec![
                    widgets::Cell::Text(name.clone()),
                    widgets::Cell::Pill(state.clone(), pill),
                    widgets::Cell::Dim(detail.clone()),
                ]
            })
            .collect();
        let versions = self.inst_versions.clone();
        let has_versions = !versions.is_empty();
        let ver_rows: Vec<Vec<widgets::Cell>> = versions
            .iter()
            .map(|v| {
                let mut state = if v.active { "当前使用".to_string() } else { "可切换".to_string() };
                state.push_str(if v.has_venv { " · 含 Python 环境" } else { " · 未创建 .venv" });
                if v.is_legacy {
                    state.push_str(" · 外部目录");
                }
                let name = if v.active {
                    widgets::Cell::Tone(v.display_name.clone(), theme::OK)
                } else {
                    widgets::Cell::Text(v.display_name.clone())
                };
                vec![
                    name,
                    widgets::Cell::Dim(v.dir.clone()),
                    widgets::Cell::Dot(state, if v.active { theme::OK } else { theme::MUTED }),
                ]
            })
            .collect();
        let sel_ver = if has_versions { Some(self.inst_selected_ver.min(versions.len() - 1)) } else { None };
        let inst_running = self.inst_running;
        let inst_pct = self.inst_progress.1;
        let inst_text = self.inst_progress.0.clone();
        let log_text = self.inst_log.iter().cloned().collect::<Vec<_>>().join("\n");

        let mut clicked_ver: Option<usize> = None;
        let mut refresh_click = false;
        let mut switch_click = false;
        let mut update_click = false;
        let mut import_click = false;
        let mut delete_click = false;
        let mut install_click = false;
        let mut cancel_click = false;
        let mut open_dir = false;

        // ---- 运行环境（128） ----
        group_box(ui, "运行环境", h_info, |ui| {
            let cw = ui.available_width();
            let n = info_rows.len();
            for (i, (label, val, col)) in info_rows.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(egui::vec2(cw, 24.0), egui::Sense::hover());
                let p = ui.painter_at(r);
                let lf = theme::text_font(12.5);
                p.text(
                    egui::pos2(r.left(), r.center().y),
                    egui::Align2::LEFT_CENTER,
                    *label,
                    lf.clone(),
                    theme::TEXT,
                );
                // 状态圆点（带柔和光晕）
                let dot = egui::pos2(r.left() + 106.0, r.center().y);
                p.circle_filled(dot, 5.5, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 36));
                p.circle_filled(dot, 3.0, *col);
                let vf = theme::text_font(12.5);
                let vx = r.left() + 118.0;
                let vw = (cw - 118.0).max(10.0);
                let t = ellipsize_text(&p, val, &vf, vw);
                p.text(
                    egui::pos2(vx, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    t,
                    vf,
                    *col,
                );
                if i + 1 < n {
                    p.line_segment(
                        [
                            egui::pos2(r.left(), r.bottom() - 0.5),
                            egui::pos2(r.right() - 4.0, r.bottom() - 0.5),
                        ],
                        egui::Stroke::new(1.0_f32, theme::blend(theme::INSET, theme::LINE_SOFT, 0.55)),
                    );
                }
            }
        });

        // ---- 安装步骤（132） ----
        group_box(ui, "安装步骤", h_steps, |ui| {
            let cw = ui.available_width();
            let ch = ui.available_height();
            widgets::table(
                ui,
                "inst_steps_list",
                cw,
                ch,
                &[
                    widgets::col("步骤", 420.0, false),
                    widgets::col("状态", 100.0, false),
                    widgets::col("说明", 0.0, false),
                ],
                &steps,
                None,
                widgets::TableOpts::default()
                    .row_h(28.0)
                    .header_h(26.0)
                    .empty(widgets::Empty::new(
                        "暂无安装步骤",
                        "点击下方「一键安装 / 修复」后，这里会显示每一步的进度。",
                    )),
            );
        });

        // ---- 引擎版本管理（146） ----
        group_box(ui, "引擎版本管理", h_ver, |ui| {
            let cw = ui.available_width();
            let list_h = (ui.available_height() - 34.0).max(20.0);
            let tresp = widgets::table(
                ui,
                "inst_ver_list",
                cw,
                list_h,
                &[
                    widgets::col("版本", 120.0, false),
                    widgets::col("位置", 300.0, false),
                    widgets::col("状态", 0.0, false),
                ],
                &ver_rows,
                sel_ver,
                widgets::TableOpts::default()
                    .row_h(28.0)
                    .header_h(26.0)
                    .empty(widgets::Empty::new(
                        "尚未安装引擎",
                        "点击下方「一键安装 / 修复」下载引擎并创建运行环境。",
                    )),
            );
            if let Some(idx) = tresp.clicked {
                if has_versions {
                    clicked_ver = Some(idx);
                }
            }
            ui.allocate_ui_with_layout(
                egui::vec2(cw, 34.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.add_space(2.0);
                    if auto_button(ui, "切换使用", theme::Btn::Normal, true, 28.0).clicked() {
                        switch_click = true;
                    }
                    if auto_button(ui, "检查更新", theme::Btn::Normal, true, 28.0).clicked() {
                        update_click = true;
                    }
                    if auto_button(ui, "导入本地 zip…", theme::Btn::Normal, true, 28.0).clicked() {
                        import_click = true;
                    }
                    if auto_button(ui, "删除旧版本", theme::Btn::Normal, true, 28.0).clicked() {
                        delete_click = true;
                    }
                    if auto_button(ui, "刷新列表", theme::Btn::Normal, true, 28.0).clicked() {
                        refresh_click = true;
                    }
                },
            );
        });

        // ---- 安装日志卡（自适应） ----
        ui.allocate_ui_with_layout(egui::vec2(w, h_log), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            theme::card(ui, egui::Margin { left: 12, right: 12, top: 10, bottom: 12 }, |ui| {
                let inner_h = (h_log - 22.0).max(30.0);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), inner_h), egui::Sense::hover());
                {
                    let p = ui.painter();
                    p.rect_filled(rect, 6.0, theme::INSET);
                    p.rect_stroke(
                        rect,
                        6.0,
                        egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
                        egui::StrokeKind::Inside,
                    );
                    if log_text.is_empty() {
                        p.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "安装日志会显示在这里。",
                            theme::text_font(12.0),
                            theme::FAINT,
                        );
                    }
                }
                let mut lui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.shrink2(egui::vec2(8.0, 6.0)))
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                );
                egui::ScrollArea::vertical()
                    .id_salt("inst_log_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(&mut lui, |ui| {
                        if !log_text.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&log_text).monospace().size(12.0).color(theme::MUTED),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        }
                    });
            });
        });

        // ---- 底部进度与按钮（72） ----
        ui.allocate_ui_with_layout(egui::vec2(w, h_bottom), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 4, bottom: 4 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let cw = ui.available_width();
                    let col1 = 150.0_f32;
                    let col2 = 100.0_f32;
                    let col3 = 120.0_f32;
                    let flex = (cw - col1 - col2 - col3).max(60.0);
                    let x1 = flex;
                    let x2 = x1 + col1;
                    let x3 = x2 + col2;
                    // 行 0（高 26）
                    let (r0, _) = ui.allocate_exact_size(egui::vec2(cw, 26.0), egui::Sense::hover());
                    {
                        let p = ui.painter_at(r0);
                        let bar_rect = egui::Rect::from_min_size(r0.min, egui::vec2(x3, 26.0));
                        let now = ui.input(|i| i.time) as f32;
                        flat_progress_bar(&p, bar_rect, inst_pct as f32 / 100.0, inst_running, now);
                        if inst_running {
                            ui.ctx().request_repaint();
                        }
                    }
                    let btn_r = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x3 + 3.0, r0.top() + 3.0),
                        egui::vec2(col3 - 6.0, 20.0),
                    );
                    if put_button(ui, btn_r, "重新检测", theme::Btn::Normal, true).clicked() {
                        refresh_click = true;
                    }
                    // 行 1（高 34）
                    let (r1, _) = ui.allocate_exact_size(egui::vec2(cw, 34.0), egui::Sense::hover());
                    {
                        let p = ui.painter_at(r1);
                        let text = if inst_text.is_empty() {
                            "准备就绪。启动器不包含 Basalt 本体，点击一键安装从 GitHub 官方发布页下载。".to_string()
                        } else {
                            inst_text.clone()
                        };
                        let f = theme::text_font(11.5);
                        let t = ellipsize_text(&p, &text, &f, (x1 - 4.0).max(10.0));
                        p.text(
                            egui::pos2(r1.left() + 1.0, r1.center().y),
                            egui::Align2::LEFT_CENTER,
                            t,
                            f,
                            theme::FAINT,
                        );
                    }
                    let b1 = egui::Rect::from_min_size(
                        egui::pos2(r1.left() + x1 + 3.0, r1.top() + 3.0),
                        egui::vec2(col1 - 6.0, 28.0),
                    );
                    if put_button(ui, b1, "一键安装 / 修复", theme::Btn::Primary, !inst_running).clicked() {
                        install_click = true;
                    }
                    let b2 = egui::Rect::from_min_size(
                        egui::pos2(r1.left() + x2 + 3.0, r1.top() + 3.0),
                        egui::vec2(col2 - 6.0, 28.0),
                    );
                    if put_button(ui, b2, "取消", theme::Btn::Normal, inst_running).clicked() {
                        cancel_click = true;
                    }
                    let b3 = egui::Rect::from_min_size(
                        egui::pos2(r1.left() + x3 + 3.0, r1.top() + 3.0),
                        egui::vec2(col3 - 6.0, 28.0),
                    );
                    if put_button(ui, b3, "打开引擎目录", theme::Btn::Normal, true).clicked() {
                        open_dir = true;
                    }
                });
        });

        // ---- 动作 ----
        if let Some(idx) = clicked_ver {
            self.inst_selected_ver = idx;
        }
        if refresh_click {
            self.refresh_versions();
        }
        if switch_click {
            if inst_running {
                self.dialog("切换版本", "正在安装或修复，请稍候。");
            } else {
                let v = if has_versions { self.inst_versions.get(self.inst_selected_ver).cloned() } else { None };
                match v {
                    None => self.dialog("切换版本", "请先在列表中选择一个引擎版本。"),
                    Some(v) => {
                        if same_path(&v.dir, &self.settings.engine_dir) {
                            self.dialog("切换版本", "该版本已经是当前使用的引擎。");
                        } else if !Path::new(&format!("{}\\bin\\basalt.exe", v.dir)).is_file() {
                            self.dialog("切换版本", "该目录中找不到 bin\\basalt.exe。");
                        } else {
                            self.settings.engine_dir = v.dir.clone();
                            self.save_config();
                            self.refresh_versions();
                            self.log(&format!("切换引擎版本：{}", v.dir));
                            self.dialog("切换版本", &format!("已切换到：{}\n新的对话与启动都会使用这个版本。", v.dir));
                        }
                    }
                }
            }
        }
        if update_click {
            self.check_update();
        }
        if import_click {
            if inst_running {
                self.dialog("导入本地引擎", "正在安装或修复，请稍候。");
            } else if let Some(p) = rfd::FileDialog::new()
                .set_title("选择 Basalt 引擎压缩包")
                .add_filter("Basalt 引擎压缩包 (*.zip)", &["zip"])
                .pick_file()
            {
                let msg = match import_zip(&self.settings.root_dir, &p.to_string_lossy()) {
                    Ok(dir) => {
                        self.settings.engine_dir = dir.clone();
                        self.save_config();
                        self.refresh_versions();
                        self.log(&format!("导入本地引擎：{}", dir));
                        format!("已导入并切换为当前引擎：{}", dir)
                    }
                    Err(e) => format!("导入失败：{}", e),
                };
                self.dialog("导入本地引擎", &msg);
            }
        }
        if delete_click {
            if inst_running {
                self.dialog("删除版本", "正在安装或修复，请稍候。");
            } else {
                let v = if has_versions { self.inst_versions.get(self.inst_selected_ver).cloned() } else { None };
                if let Some(v) = v {
                    self.confirm_title = "删除版本".into();
                    self.confirm_text = format!("确定删除这个引擎版本吗？\n{}\n该操作不可撤销。", v.dir);
                    self.confirm_action = format!("delete_version|{}", v.dir);
                } else {
                    self.dialog("删除版本", "请先在列表中选择要删除的版本。");
                }
            }
        }
        if install_click && !inst_running {
            self.confirm_title = "一键安装".into();
            self.confirm_text = "将从 GitHub 官方发布页下载 Basalt 引擎（约 80 MB），随后用 uv 创建 Python 3.12 环境并安装依赖。\n引擎不会打包在启动器内。继续？".into();
            self.confirm_action = "install".into();
        }
        if cancel_click {
            self.inst_cancel.store(true, Ordering::Relaxed);
            self.inst_progress.0 = "正在取消…".into();
        }
        if open_dir {
            let dir = self.settings.engine_dir.clone();
            let _ = std::fs::create_dir_all(&dir);
            self.open_folder_checked(&dir);
        }
    }

    pub fn ui_modeldownload(&mut self, ui: &mut egui::Ui) {
        let w = ui.available_width();
        let h = ui.available_height();
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let h_top = 62.0_f32;
        let h_bottom = 58.0_f32;
        let h_actions = 40.0_f32;
        let h_mid = (h - h_top - h_bottom - h_actions).max(100.0);

        let hf = self.settings.hf_endpoint.clone();
        let models_dir = self.download_dir();
        let searching = self.dl_searching;
        let tree_loading = self.dl_tree_loading;
        let downloading = self.dl_downloading;
        let repo = self.dl_repo.clone();
        let results = self.dl_results.clone();
        let files = self.dl_files.clone();
        let selected = self.dl_selected;
        let status = self.dl_status.clone();
        let detail_msg = self.dl_detail_msg.clone();
        let src_state = self.dl_source.clone();
        let progress = self.dl_progress;

        let mut do_search = false;
        let mut open_dir = false;
        let mut back = false;
        let mut load_repo: Option<String> = None;
        let mut do_download = false;
        let mut cancel_dl = false;
        let mut use_model = false;
        let mut clicked_file: Option<usize> = None;

        // ---- 顶部两行（62） ----
        ui.allocate_ui_with_layout(egui::vec2(w, h_top), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 2 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let cw = ui.available_width();
                    let c0 = 64.0_f32;
                    let c2 = 188.0_f32;
                    let c3 = 128.0_f32;
                    let c4 = 84.0_f32;
                    let c5 = 112.0_f32;
                    let flex = (cw - c0 - c2 - c3 - c4 - c5).max(80.0);
                    let x1 = c0;
                    let x2 = x1 + flex;
                    let x3 = x2 + c2;
                    let x4 = x3 + c3;
                    let x5 = x4 + c4;
                    let (r0, _) = ui.allocate_exact_size(egui::vec2(cw, 28.0), egui::Sense::hover());
                    {
                        let p = ui.painter_at(r0);
                        p.text(
                            egui::pos2(r0.left() + 4.0, r0.center().y),
                            egui::Align2::LEFT_CENTER,
                            "搜索",
                            theme::text_font(12.5),
                            theme::TEXT,
                        );
                    }
                    // 搜索框
                    let srect = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x1, r0.top() + 1.0),
                        egui::vec2((flex - 6.0).max(60.0), 26.0),
                    );
                    let mut sui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(srect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    sui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let sresp = theme::text_input(&mut sui, &mut self.dl_query, srect.width(), "");
                    if sresp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        do_search = true;
                    }
                    // 固定后缀复选框（禁用态）
                    let crect = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x2, r0.top()),
                        egui::vec2(c2, 28.0),
                    );
                    let mut cui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(crect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    cui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    disabled_checkbox(&mut cui, "basalt 后缀（强制）");
                    // 按钮
                    let b3 = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x3 + 3.0, r0.top() + 1.0),
                        egui::vec2(c3 - 6.0, 26.0),
                    );
                    if put_button(ui, b3, "搜索模型", theme::Btn::Primary, !searching).clicked() {
                        do_search = true;
                    }
                    let b4 = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x4 + 3.0, r0.top() + 1.0),
                        egui::vec2(c4 - 6.0, 26.0),
                    );
                    if put_button(ui, b4, "打开目录", theme::Btn::Normal, true).clicked() {
                        open_dir = true;
                    }
                    let b5 = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x5 + 3.0, r0.top() + 1.0),
                        egui::vec2(c5 - 6.0, 26.0),
                    );
                    if put_button(ui, b5, "返回模型列表", theme::Btn::Normal, true).clicked() {
                        back = true;
                    }
                    // 行 1：源信息
                    let (r1, _) = ui.allocate_exact_size(egui::vec2(cw, 26.0), egui::Sense::hover());
                    let src_text = if src_state.is_empty() {
                        format!("源：{}", hf)
                    } else {
                        src_state.clone()
                    };
                    let p = ui.painter_at(r1);
                    let f = theme::text_font(11.5);
                    let t = ellipsize_text(&p, &src_text, &f, (cw - x1 - 4.0).max(10.0));
                    p.text(
                        egui::pos2(r1.left() + x1, r1.center().y),
                        egui::Align2::LEFT_CENTER,
                        t,
                        f,
                        theme::FAINT,
                    );
                });
        });

        // ---- 中部：仓库列表 + 文件列表 ----
        ui.allocate_ui_with_layout(egui::vec2(w, h_mid), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let left_w = ((w * 0.58).floor()).clamp(120.0, (w - 258.0).max(120.0));
            let gap = 8.0_f32;
            let right_w = (w - left_w - gap).max(60.0);
            ui.allocate_ui_with_layout(
                egui::vec2(w, h_mid),
                egui::Layout::left_to_right(egui::Align::TOP),
                |ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    // 仓库列表
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, h_mid),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            let repo_rows: Vec<Vec<widgets::Cell>> = results
                                .iter()
                                .map(|(id, dl, upd)| {
                                    vec![
                                        widgets::Cell::Text(id.clone()),
                                        widgets::Cell::Dim(thousands(*dl)),
                                        widgets::Cell::Dim(upd.clone()),
                                    ]
                                })
                                .collect();
                            let sel_idx = results.iter().position(|(id, _, _)| id == repo.trim());
                            let repo_empty = if searching && results.is_empty() {
                                widgets::Empty::loading(
                                    "正在搜索模型仓库…",
                                    format!("源：{}", hf.trim_end_matches('/')),
                                )
                            } else if results.is_empty()
                                && !searching
                                && (src_state.contains("找到 0 个仓库") || src_state.starts_with("搜索失败："))
                            {
                                widgets::Empty::new(
                                    "没有找到 basalt 后缀的仓库",
                                    "可直接在下方输入仓库 ID 加载文件，或更换关键词后重试。",
                                )
                            } else {
                                widgets::Empty::new(
                                    "搜索 basalt 模型仓库",
                                    "输入关键词后点「搜索模型」，结果会列在这里。",
                                )
                            };
                            let tresp = widgets::table(
                                ui,
                                "md_repo_list",
                                left_w,
                                h_mid,
                                &[
                                    widgets::col("仓库", 280.0, false),
                                    widgets::col("下载", 70.0, true),
                                    widgets::col("更新", 90.0, false),
                                ],
                                &repo_rows,
                                sel_idx,
                                widgets::TableOpts::default().empty(repo_empty),
                            );
                            if let Some(idx) = tresp.clicked {
                                if let Some((id, _, _)) = results.get(idx) {
                                    load_repo = Some(id.clone());
                                }
                            }
                        },
                    );
                    // 右侧：文件列表 + 详情
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, h_mid),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            let file_h = (h_mid - 44.0).max(40.0);
                            let file_rows: Vec<Vec<widgets::Cell>> = files
                                .iter()
                                .map(|(p, sz)| {
                                    vec![
                                        widgets::Cell::Text(p.clone()),
                                        widgets::Cell::Dim(human_size(*sz as i64)),
                                    ]
                                })
                                .collect();
                            let file_empty = if tree_loading {
                                widgets::Empty::loading(
                                    format!("正在读取 {} 的文件列表…", repo.trim()),
                                    "请稍候",
                                )
                            } else if !self.dl_loaded_repo.is_empty() {
                                widgets::Empty::new(
                                    "该仓库没有 .basalt 文件（main 分支）",
                                    "可在左侧选择其它仓库，或在下方输入其它仓库 ID。",
                                )
                            } else {
                                widgets::Empty::new(
                                    "选择仓库查看模型文件",
                                    "点击左侧仓库，或输入仓库 ID 后点「加载文件」。",
                                )
                            };
                            let tresp = widgets::table(
                                ui,
                                "md_file_list",
                                right_w,
                                file_h,
                                &[widgets::col("模型文件", 170.0, false), widgets::col("大小", 70.0, true)],
                                &file_rows,
                                selected,
                                widgets::TableOpts::default().empty(file_empty),
                            );
                            if let Some(idx) = tresp.clicked {
                                clicked_file = Some(idx);
                            }
                            ui.add_space(4.0);
                            // 详情（高 40）
                            let (dr, _) = ui.allocate_exact_size(egui::vec2(right_w, 40.0), egui::Sense::hover());
                            let nv = NvidiaInfo {
                                found: self.mon.has_gpu,
                                name: self.mon.gpu_name.clone(),
                                vram_mib: self.mon.vram_total_mib,
                                count: self.mon.gpu_count,
                                ..Default::default()
                            };
                            let ram = if self.mon.ram_total > 0 { self.mon.ram_total } else { total_ram_bytes() };
                            let (detail, dcol) = if tree_loading {
                                (format!("正在读取 {} 的文件列表…", repo.trim()), theme::FAINT)
                            } else if !detail_msg.is_empty() {
                                let c = if detail_msg.starts_with("读取文件失败") {
                                    theme::ERR
                                } else {
                                    theme::FAINT
                                };
                                (detail_msg.clone(), c)
                            } else if let Some(i) = selected {
                                if let Some((p, sz)) = files.get(i) {
                                    let fname = Path::new(p)
                                        .file_name()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                    let local = Path::new(&models_dir).join(&fname);
                                    let mut info = get_model_info(&local.to_string_lossy());
                                    info.size_bytes = *sz;
                                    let up = p.to_uppercase();
                                    info.is_moe = ["-A4B", "-A3B", "-A22B"].iter().any(|k| up.contains(k));
                                    let v = model_verdict(&info, &nv, ram);
                                    let c = match v.status {
                                        CheckStatus::Fail => theme::ERR,
                                        CheckStatus::Warn => theme::WARN,
                                        _ => theme::OK,
                                    };
                                    (format!("{}　{}　—　{}", p, human_size(*sz as i64), v.detail), c)
                                } else {
                                    (String::new(), theme::FAINT)
                                }
                            } else {
                                (String::new(), theme::FAINT)
                            };
                            let dp = ui.painter_at(dr);
                            let df = theme::text_font(11.5);
                            let galley = dp.layout(detail, df, dcol, (right_w - 8.0).max(20.0));
                            dp.galley(egui::pos2(dr.left() + 2.0, dr.top() + 4.0), galley, dcol);
                        },
                    );
                },
            );
        });

        // ---- 仓库 ID / 进度 / 下载（58） ----
        ui.allocate_ui_with_layout(egui::vec2(w, h_bottom), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 2, bottom: 2 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let cw = ui.available_width();
                    let c0 = 54.0_f32;
                    let c2 = 80.0_f32;
                    let c4 = 90.0_f32;
                    let rem = (cw - c0 - c2 - c4).max(120.0);
                    let col1 = (rem * 100.0 / 160.0).floor();
                    let col3 = rem - col1;
                    let x1 = c0;
                    let x2 = x1 + col1;
                    let x3 = x2 + c2;
                    let x4 = x3 + col3;
                    // 行 0（高 26）
                    let (r0, _) = ui.allocate_exact_size(egui::vec2(cw, 26.0), egui::Sense::hover());
                    {
                        let p = ui.painter_at(r0);
                        p.text(
                            egui::pos2(r0.left() + 4.0, r0.center().y),
                            egui::Align2::LEFT_CENTER,
                            "仓库 ID",
                            theme::text_font(12.5),
                            theme::TEXT,
                        );
                    }
                    let trect = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x1 + 3.0, r0.top() + 2.0),
                        egui::vec2((col1 - 6.0).max(60.0), 22.0),
                    );
                    let mut tui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(trect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    tui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let tresp = theme::text_input(&mut tui, &mut self.dl_repo, trect.width(), "");
                    if tresp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let id = self.dl_repo.trim().to_string();
                        if !id.is_empty() {
                            load_repo = Some(id);
                        }
                    }
                    let lb = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x2 + 3.0, r0.top() + 2.0),
                        egui::vec2(c2 - 6.0, 22.0),
                    );
                    if put_button(ui, lb, "加载文件", theme::Btn::Normal, !tree_loading).clicked() {
                        let id = self.dl_repo.trim().to_string();
                        if !id.is_empty() {
                            load_repo = Some(id);
                        }
                    }
                    {
                        let p = ui.painter_at(r0);
                        let bar = egui::Rect::from_min_size(
                            egui::pos2(r0.left() + x3, r0.top()),
                            egui::vec2(col3, 26.0),
                        )
                        .shrink2(egui::vec2(6.0, 6.0));
                        let frac = if progress.1 > 0 { progress.0 as f32 / progress.1 as f32 } else { 0.0 };
                        let now = ui.input(|i| i.time) as f32;
                        flat_progress_bar(&p, bar, frac, downloading, now);
                        if downloading {
                            ui.ctx().request_repaint();
                        }
                    }
                    let db = egui::Rect::from_min_size(
                        egui::pos2(r0.left() + x4 + 3.0, r0.top() + 2.0),
                        egui::vec2(c4 - 6.0, 22.0),
                    );
                    let can_dl = !downloading;
                    if put_button(ui, db, "下载", theme::Btn::Primary, can_dl).clicked() {
                        do_download = true;
                    }
                    // 行 1（高 24）
                    let (r1, _) = ui.allocate_exact_size(egui::vec2(cw, 24.0), egui::Sense::hover());
                    let plabel = if status.is_empty() {
                        format!("模型目录：{}", models_dir)
                    } else {
                        status.clone()
                    };
                    let p = ui.painter_at(r1);
                    let f = theme::text_font(11.5);
                    let avail_w = (cw - x3).max(10.0);
                    let t = ellipsize_text(&p, &plabel, &f, avail_w);
                    p.text(
                        egui::pos2(r1.left() + x3, r1.center().y),
                        egui::Align2::LEFT_CENTER,
                        t,
                        f,
                        theme::FAINT,
                    );
                });
        });

        // ---- 底部动作行（40） ----
        ui.allocate_ui_with_layout(egui::vec2(w, h_actions), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 4, bottom: 4 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let cw = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 32.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            if auto_button(ui, "取消下载", theme::Btn::Normal, downloading, 28.0).clicked() {
                                cancel_dl = true;
                            }
                            let can_use = (!self.dl_last.is_empty() && Path::new(&self.dl_last).is_file())
                                || selected
                                    .and_then(|i| files.get(i))
                                    .map(|(p, _)| {
                                        let fname = Path::new(p)
                                            .file_name()
                                            .map(|s| s.to_string_lossy().to_string())
                                            .unwrap_or_default();
                                        Path::new(&models_dir).join(fname).is_file()
                                    })
                                    .unwrap_or(false);
                            if auto_button(ui, "设为当前模型", theme::Btn::Normal, can_use, 28.0).clicked() {
                                use_model = true;
                            }
                            if auto_button(ui, "打开模型目录", theme::Btn::Normal, true, 28.0).clicked() {
                                open_dir = true;
                            }
                            let note = format!(
                                "只显示 .basalt 文件，请选一个下载；默认保存到 {}，支持断点续传与 LFS SHA-256 校验。",
                                models_dir
                            );
                            let rem_w = (ui.available_width() - 4.0).max(10.0);
                            let (nr, _) = ui.allocate_exact_size(egui::vec2(rem_w, 28.0), egui::Sense::hover());
                            let p = ui.painter_at(nr);
                            let f = theme::text_font(11.5);
                            let t = ellipsize_text(&p, &note, &f, rem_w);
                            p.text(
                                egui::pos2(nr.left() + 4.0, nr.center().y),
                                egui::Align2::LEFT_CENTER,
                                t,
                                f,
                                theme::FAINT,
                            );
                        },
                    );
                });
        });

        // ---- 动作 ----
        if do_search {
            self.start_model_search();
        }
        if open_dir {
            let dir = self.download_dir();
            let _ = std::fs::create_dir_all(&dir);
            self.open_folder_checked(&dir);
        }
        if back {
            self.page = Page::ModelList;
            self.refresh_models();
        }
        if let Some(id) = load_repo {
            self.dl_repo = id.clone();
            self.load_repo_tree(&id);
        }
        if let Some(idx) = clicked_file {
            self.dl_selected = Some(idx);
            self.dl_detail_msg.clear();
        }
        if do_download {
            if let Some(i) = self.dl_selected {
                if let Some((f, sz)) = self.dl_files.get(i).cloned() {
                    let repo_id = self.dl_repo.trim().to_string();
                    if !repo_id.is_empty() {
                        self.start_model_download(&repo_id, &f, sz);
                    }
                }
            } else {
                self.dialog("下载", "请先选择要下载的 .basalt 文件。");
            }
        }
        if cancel_dl {
            self.dl_cancel.store(true, Ordering::Relaxed);
            self.dl_status = "正在取消…".into();
        }
        if use_model {
            let mut model_file = self.dl_last.clone();
            if model_file.trim().is_empty() || !Path::new(&model_file).is_file() {
                if let Some(i) = self.dl_selected {
                    if let Some((f, _)) = self.dl_files.get(i).cloned() {
                        model_file = self.download_dir_path(&f);
                    }
                }
            }
            if model_file.trim().is_empty() || !Path::new(&model_file).is_file() {
                self.dialog("提示", "模型文件尚未下载完成。");
            } else {
                self.set_model(&model_file);
                self.dialog(
                    "模型",
                    &format!(
                        "已设为当前模型：{}\n可到「启动参数」页调整参数并启动。",
                        model_file
                    ),
                );
                self.page = Page::Launch;
            }
        }
    }
}

// ---------------- 模型列表 ----------------

impl BasaltApp {
    pub fn ui_modellist(&mut self, ui: &mut egui::Ui) {
        let mut go_download = false;
        let mut refresh = false;
        let mut import = false;
        let mut open_dir = false;
        let mut register = false;
        let mut use_sel = false;
        let mut open_sel = false;
        let mut copy_sel = false;
        let mut remove_sel = false;

        let mut entries = self.models.clone();
        entries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.path.to_lowercase().cmp(&b.path.to_lowercase()))
        });
        if !entries.iter().any(|m| same_path(&m.path, &self.model_sel)) {
            let cur = self.model_path.clone();
            self.model_sel = if !cur.trim().is_empty() && entries.iter().any(|m| same_path(&m.path, &cur)) {
                cur
            } else {
                entries.first().map(|m| m.path.clone()).unwrap_or_default()
            };
        }
        if self.model_sel != self.ml_status_sel {
            self.ml_status_sel = self.model_sel.clone();
            self.ml_status.clear();
        }
        let sel_path = self.model_sel.clone();
        let sel_entry = entries.iter().find(|m| same_path(&m.path, &sel_path)).cloned();
        let current = self.model_path.clone();

        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 22,
                right: 22,
                top: 14,
                bottom: 14,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // 顶栏按钮（高 46，右对齐）
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 46.0),
                    egui::Layout::right_to_left(egui::Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add_space(2.0);
                        if theme::button(ui, "刷新", theme::Btn::Normal, true, 0.0, 28.0).clicked() {
                            refresh = true;
                        }
                        if theme::button(ui, "打开模型目录", theme::Btn::Normal, true, 0.0, 28.0).clicked() {
                            open_dir = true;
                        }
                        if theme::button(ui, "导入 .basalt 文件…", theme::Btn::Primary, true, 0.0, 28.0).clicked() {
                            import = true;
                        }
                    },
                );

                // 模型列表卡片（自适应剩余高度）
                let card_h = (ui.available_height() - 48.0 - 118.0 - 28.0).max(160.0);
                theme::card(
                    ui,
                    egui::Margin {
                        left: 14,
                        right: 14,
                        top: 10,
                        bottom: 12,
                    },
                    |ui| {
                        ui.set_min_height((card_h - 22.0).max(100.0));
                        // 计数标题 + 数量徽标
                        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::hover());
                        let tp = ui.painter_at(r);
                        let title_font = theme::bold_font(14.0);
                        tp.text(
                            egui::pos2(r.left(), r.center().y),
                            egui::Align2::LEFT_CENTER,
                            "已发现的模型",
                            title_font.clone(),
                            theme::TEXT,
                        );
                        let tw = tp
                            .layout_no_wrap("已发现的模型".to_string(), title_font, theme::TEXT)
                            .size()
                            .x;
                        widgets::paint_pill(&tp, r.left() + tw + 8.0, r.center().y, &entries.len().to_string(), theme::ACCENT, theme::INSET);
                        // 提示
                        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
                        ui.painter_at(r).text(
                            egui::pos2(r.left(), r.center().y),
                            egui::Align2::LEFT_CENTER,
                            "自动扫描模型目录，也可导入或手动登记任意位置的 .basalt 文件；只登记路径，不复制、不联网下载。",
                            egui::FontId::proportional(11.0),
                            theme::FAINT,
                        );
                        // 自绘数据表
                        let full_w = ui.available_width();
                        let inner_w = (full_w - 8.0).max(200.0);
                        let col_size = 96.0_f32;
                        let col_fmt = 78.0_f32;
                        let col_state = 78.0_f32;
                        let col_model = ((inner_w - col_size - col_fmt - col_state) * 0.42).max(120.0);
                        let col_path = (inner_w - col_model - col_size - col_fmt - col_state).max(100.0);
                        let cols = [
                            widgets::col("模型", col_model, false),
                            widgets::col("大小", col_size, true),
                            widgets::col("格式", col_fmt, false),
                            widgets::col("状态", col_state, false),
                            widgets::col("路径", col_path, false),
                        ];
                        let rows: Vec<Vec<widgets::Cell>> = entries
                            .iter()
                            .map(|m| {
                                let is_cur = !current.trim().is_empty() && same_path(&m.path, &current);
                                let name_cell = if m.missing {
                                    widgets::Cell::Tone(m.name.clone(), theme::ERR)
                                } else if m.version.is_none() {
                                    widgets::Cell::Tone(m.name.clone(), theme::WARN)
                                } else if is_cur {
                                    widgets::Cell::Tone(m.name.clone(), theme::OK)
                                } else {
                                    widgets::Cell::Text(m.name.clone())
                                };
                                let fmt_cell = if m.missing {
                                    widgets::Cell::Pill("缺失".to_string(), theme::ERR)
                                } else {
                                    match m.version {
                                        Some(v) => widgets::Cell::Pill(format!("v{}", v), theme::INFO),
                                        None => widgets::Cell::Pill("无效".to_string(), theme::WARN),
                                    }
                                };
                                let state_cell = if is_cur {
                                    widgets::Cell::Pill("当前".to_string(), theme::OK)
                                } else {
                                    widgets::Cell::Text(String::new())
                                };
                                vec![
                                    name_cell,
                                    widgets::Cell::Dim(human_size(m.size as i64)),
                                    fmt_cell,
                                    state_cell,
                                    widgets::Cell::Dim(m.path.clone()),
                                ]
                            })
                            .collect();
                        let sel_idx = entries.iter().position(|m| same_path(&m.path, &sel_path));
                        let rows_h = (card_h - 22.0 - 75.0).max(40.0);
                        let empty = if entries.is_empty() {
                            widgets::Empty::new(
                                "还没有发现 .basalt 模型",
                                "把模型放到模型目录，或点击右上角「导入 .basalt 文件…」登记路径。",
                            )
                        } else {
                            widgets::Empty::new("", "")
                        };
                        let tresp = widgets::table(
                            ui,
                            "models_scroll",
                            full_w,
                            rows_h,
                            &cols,
                            &rows,
                            sel_idx,
                            widgets::TableOpts::default().empty(empty),
                        );
                        let clicked_row: Option<String> = tresp.clicked.and_then(|i| entries.get(i).map(|m| m.path.clone()));
                        let dbl_row: Option<String> = tresp.double_clicked.and_then(|i| entries.get(i).map(|m| m.path.clone()));
                        if let Some(p) = clicked_row {
                            if !same_path(&self.model_sel, &p) {
                                self.ml_status.clear();
                            }
                            self.model_sel = p;
                        }
                        if let Some(p) = dbl_row {
                            self.model_sel = p;
                            self.ml_status.clear();
                            use_sel = true;
                        }
                    },
                );

                // 底部工具栏（高 48）
                let has_sel = sel_entry.is_some();
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 48.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if theme::button(ui, "从列表移除", theme::Btn::Normal, has_sel, 0.0, 28.0).clicked() {
                            remove_sel = true;
                        }
                        if theme::button(ui, "复制路径", theme::Btn::Normal, has_sel, 0.0, 28.0).clicked() {
                            copy_sel = true;
                        }
                        if theme::button(ui, "打开位置", theme::Btn::Normal, has_sel, 0.0, 28.0).clicked() {
                            open_sel = true;
                        }
                        if theme::button(ui, "设为当前模型", theme::Btn::Primary, has_sel, 0.0, 28.0).clicked() {
                            use_sel = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            if theme::button(ui, "下载模型", theme::Btn::Primary, true, 0.0, 28.0).clicked() {
                                go_download = true;
                            }
                        });
                    },
                );

                // 手动登记路径卡片（高 118）
                theme::card(
                    ui,
                    egui::Margin {
                        left: 14,
                        right: 14,
                        top: 10,
                        bottom: 10,
                    },
                    |ui| {
                        ui.set_min_height(98.0);
                        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
                        ui.painter_at(r).text(
                            egui::pos2(r.left(), r.center().y),
                            egui::Align2::LEFT_CENTER,
                            "手动登记路径",
                            theme::bold_font(13.3),
                            theme::TEXT,
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 32.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let input_w = (ui.available_width() - 92.0).max(120.0);
                                let resp = theme::text_input(ui, &mut self.reg_path, input_w, "");
                                if resp.has_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    register = true;
                                }
                                if theme::button(ui, "登记", theme::Btn::Normal, true, 86.0, 28.0).clicked() {
                                    register = true;
                                }
                            },
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("填写 .basalt 文件的完整路径；适合模型放在移动硬盘或其他目录。")
                                .size(11.0)
                                .color(theme::FAINT),
                        );
                    },
                );

                // 状态栏（高 28）
                let status = if !self.ml_status.is_empty() {
                    self.ml_status.clone()
                } else if let Some(e) = &sel_entry {
                    let fmt_text = if e.missing {
                        "缺失".to_string()
                    } else {
                        match e.version {
                            Some(v) => format!("v{}", v),
                            None => "无效".to_string(),
                        }
                    };
                    let tail = if !e.missing && e.version.is_some() {
                        e.modified.clone()
                    } else {
                        e.header_err.clone()
                    };
                    let is_cur = !current.trim().is_empty() && same_path(&e.path, &current);
                    let base = format!(
                        "{} ｜ {} ｜ {} ｜ {} ｜ {}",
                        e.name,
                        human_size(e.size as i64),
                        fmt_text,
                        tail,
                        e.path
                    );
                    if is_cur {
                        format!("当前模型：{}", base)
                    } else {
                        base
                    }
                } else if entries.is_empty() {
                    format!("未找到 .basalt 模型。模型目录：{}", self.settings.models_dir)
                } else {
                    format!("共 {} 个模型；选中后可设为当前模型，右键列表或文字可复制。", entries.len())
                };
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
                let p = ui.painter_at(r);
                let font = egui::FontId::proportional(11.5);
                let t = ellipsize_text(&p, &status, &font, r.width());
                p.text(egui::pos2(r.left(), r.center().y), egui::Align2::LEFT_CENTER, t, font, theme::FAINT);
            });

        // ===== 动作 =====
        if refresh {
            self.refresh_models();
            self.ml_status = format!("已刷新，共 {} 个模型。", self.models.len());
        }
        if open_dir {
            let dir = self.settings.models_dir.clone();
            let _ = std::fs::create_dir_all(&dir);
            self.open_folder_checked(&dir);
        }
        if go_download {
            self.page = Page::ModelDownload;
        }
        if import {
            let mut dlg = rfd::FileDialog::new()
                .set_title("导入 .basalt 模型")
                .add_filter("Basalt 模型 (*.basalt)", &["basalt"]);
            if Path::new(&self.settings.models_dir).is_dir() {
                dlg = dlg.set_directory(&self.settings.models_dir);
            }
            if let Some(p) = dlg.pick_file() {
                let path = p.to_string_lossy().to_string();
                if self.register_model_path(&path) {
                    let n = norm_path(&path);
                    self.model_sel = n.clone();
                    self.ml_status_sel = n;
                }
            }
        }
        if register {
            let raw = self.reg_path.clone();
            if self.register_model_path(&raw) {
                self.reg_path.clear();
                let n = norm_path(&raw);
                self.model_sel = n.clone();
                self.ml_status_sel = n;
                self.ml_status = format!("已登记模型：{}", norm_path(&raw));
            }
        }
        if use_sel {
            let p = self.model_sel.clone();
            let entry = entries.iter().find(|m| same_path(&m.path, &p)).cloned();
            let exists = !entry.as_ref().map(|e| e.missing).unwrap_or(true) && Path::new(&p).is_file();
            if exists {
                self.set_model(&p);
                self.refresh_models();
                self.ml_status = format!("已设为当前模型：{}", p);
            } else if !p.is_empty() {
                self.dialog("模型列表", &format!("模型文件不存在：\n{}", p));
            }
        }
        if open_sel {
            let p = self.model_sel.clone();
            if Path::new(&p).is_file() {
                let _ = open_folder_select(&p);
            } else {
                let mut dir = Path::new(&p)
                    .parent()
                    .map(|x| x.to_string_lossy().to_string())
                    .unwrap_or_default();
                if dir.is_empty() || !Path::new(&dir).is_dir() {
                    dir = self.settings.models_dir.clone();
                }
                self.open_folder_checked(&dir);
            }
        }
        if copy_sel {
            ui.ctx().copy_text(self.model_sel.clone());
            self.ml_status = format!("已复制路径：{}", self.model_sel.clone());
        }
        if remove_sel {
            let p = self.model_sel.clone();
            if p.is_empty() {
                return;
            }
            let name = entries
                .iter()
                .find(|m| same_path(&m.path, &p))
                .map(|m| m.name.clone())
                .unwrap_or_else(|| {
                    Path::new(&p)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default()
                });
            self.confirm_title = "从列表移除".into();
            self.confirm_text = format!(
                "从列表中移除「{}」？\n只移除列表记录，不会删除模型文件。",
                name
            );
            self.confirm_action = format!("remove_model|{}", p);
        }
    }

    /// 导入或登记模型路径（对齐原版 RegisterPath 校验逻辑）。
    pub fn register_model_path(&mut self, raw: &str) -> bool {
        let full = norm_path(raw);
        if full.is_empty() {
            self.dialog("登记模型", "请输入 .basalt 模型文件的完整路径。");
            return false;
        }
        if !full.to_lowercase().ends_with(".basalt") {
            self.dialog("登记模型", &format!("文件后缀不是 .basalt，已拒绝导入或登记：\n{}", full));
            return false;
        }
        if !Path::new(&full).is_file() {
            self.dialog("登记模型", &format!("文件不存在：\n{}", full));
            return false;
        }
        remove_path(&mut self.registry.hidden, &full);
        add_unique(&mut self.registry.registered, &full);
        self.registry.save(&mut self.store);
        let _ = self.store.save();
        self.refresh_models();
        true
    }
}

// ---------------- 启动参数 ----------------

struct PlanStripData {
    level: String,
    title: String,
    message: String,
    summary: String,
}

fn parse_int_setting(raw: &str, fallback: i32) -> i32 {
    let t = raw.trim();
    if t.is_empty() {
        return fallback;
    }
    if let Ok(v) = t.parse::<i32>() {
        return v;
    }
    let n = normalize_count(t);
    if let Ok(v) = n.parse::<i32>() {
        return v;
    }
    fallback
}

fn readonly_box(ui: &mut egui::Ui, text: &str, w: f32, h: f32, fill: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6.0, fill);
    let font = theme::text_font(12.5);
    let max_w = (w - 14.0).max(10.0);
    let clipped = ellipsize_text(&p, text, &font, max_w);
    p.text(
        egui::pos2(rect.left() + 7.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        clipped,
        font,
        theme::TEXT,
    );
    resp
}

fn cmd_box(ui: &mut egui::Ui, text: &str, w: f32, h: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 6.0, theme::INSET);
    }
    let clip = rect.shrink2(egui::vec2(8.0, 5.0));
    let p2 = ui.painter_at(clip);
    let font = egui::FontId::monospace(12.0);
    let galley = p2.layout(text.to_string(), font, theme::TEXT, clip.width());
    p2.galley(egui::pos2(clip.left(), clip.top()), galley, theme::TEXT);
}

/// 可输入的下拉框：左侧文本输入 + 右侧 ▾，点击箭头弹出选项列表。
fn combo_edit(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[&str], width: f32) -> bool {
    let mut changed = false;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::hover());
    let open_id = ui.make_persistent_id(("lp_combo_open", id));
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    let edit_w = width - 26.0;
    let edit_rect = egui::Rect::from_min_size(rect.min, egui::vec2(edit_w, 26.0));
    let mut eui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(edit_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    eui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let resp = eui.add(
        egui::TextEdit::singleline(value)
            .margin(egui::Margin::symmetric(8, 5))
            .font(egui::FontId::proportional(12.5)),
    );
    changed |= resp.changed();
    let arrow_rect = egui::Rect::from_min_max(egui::pos2(rect.right() - 26.0, rect.top()), rect.max);
    let arrow_id = ui.make_persistent_id(("lp_combo_arrow", id));
    let arrow_resp = ui.interact(arrow_rect, arrow_id, egui::Sense::click());
    if arrow_resp.clicked() {
        open = !open;
    }
    let hovered = arrow_resp.hovered();
    {
        let p = ui.painter();
        let ar = arrow_rect.shrink(2.0);
        if open || hovered {
            p.rect_filled(ar, 5.0, if open { theme::blend(theme::RAISED, theme::ACCENT, 0.18) } else { theme::RAISED });
        }
        let cx = arrow_rect.center().x;
        let cy = arrow_rect.center().y;
        let col = if open {
            theme::ACCENT
        } else if hovered {
            theme::TEXT
        } else {
            theme::MUTED
        };
        p.add(egui::Shape::line(
            vec![
                egui::pos2(cx - 4.0, cy - 2.0),
                egui::pos2(cx, cy + 2.0),
                egui::pos2(cx + 4.0, cy - 2.0),
            ],
            egui::Stroke::new(1.5_f32, col),
        ));
    }
    if open {
        let area_id = egui::Id::new(("lp_combo_area", id));
        let area = egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(rect.left(), rect.bottom() + 3.0))
            .show(ui.ctx(), |ui| {
                let shadow = egui::epaint::Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 0,
                    color: Color32::from_black_alpha(120),
                };
                egui::Frame::new()
                    .fill(theme::RAISED)
                    .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(4))
                    .shadow(shadow)
                    .show(ui, |ui| {
                        ui.set_min_width((width - 8.0).max(80.0));
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
                        let item_w = ui.available_width().max(width - 16.0);
                        for opt in options {
                            let label = if opt.is_empty() { "（留空 / 默认）" } else { *opt };
                            let selected = value == opt;
                            let (ir, ir_resp) = ui.allocate_exact_size(egui::vec2(item_w, 26.0), egui::Sense::click());
                            let ip = ui.painter_at(ir);
                            if selected {
                                ip.rect_filled(ir, 6.0, theme::blend(theme::RAISED, theme::ACCENT, 0.16));
                            } else if ir_resp.hovered() {
                                ip.rect_filled(ir, 6.0, theme::blend(theme::RAISED, theme::TEXT, 0.06));
                            }
                            let fore = if selected { theme::ACCENT } else { theme::TEXT };
                            let f = theme::text_font(12.2);
                            let t = ellipsize_text(&ip, label, &f, (ir.width() - 34.0).max(10.0));
                            ip.text(
                                egui::pos2(ir.left() + 9.0, ir.center().y),
                                egui::Align2::LEFT_CENTER,
                                t,
                                f,
                                fore,
                            );
                            if selected {
                                let cx = ir.right() - 14.0;
                                let cy = ir.center().y;
                                ip.add(egui::Shape::line(
                                    vec![
                                        egui::pos2(cx - 4.0, cy + 0.5),
                                        egui::pos2(cx - 1.0, cy + 3.5),
                                        egui::pos2(cx + 4.5, cy - 3.0),
                                    ],
                                    egui::Stroke::new(1.6_f32, theme::ACCENT),
                                ));
                            }
                            if ir_resp.clicked() {
                                *value = opt.to_string();
                                changed = true;
                                open = false;
                            }
                        }
                    });
            });
        let popup_rect = area.response.rect;
        if ui.input(|i| i.pointer.any_click()) {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if !popup_rect.contains(pos) && !arrow_rect.contains(pos) {
                    open = false;
                }
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    changed
}

impl BasaltApp {
    fn compute_plan(&self, model_path: &str) -> PlanStripData {
        let info = |message: &str| PlanStripData {
            level: "info".into(),
            title: "资源规划".into(),
            message: message.to_string(),
            summary: String::new(),
        };
        if self.launch.mock {
            return info("Mock 引擎不加载模型，无需分配显存 / 内存。");
        }
        if model_path.trim().is_empty() {
            return info("请选择 .basalt 模型文件，这里会按显卡显存与系统内存估算固定权重、KV 和路由专家的分层。");
        }
        let pack = crate::planner::load_pack(model_path);
        if !pack.ok {
            return PlanStripData {
                level: "warn".into(),
                title: "资源规划".into(),
                message: format!("无法读取模型包信息：{}", pack.error_text),
                summary: String::new(),
            };
        }
        if !self.mon.has_gpu || self.mon.vram_total_mib <= 0 {
            return PlanStripData {
                level: "warn".into(),
                title: "资源规划".into(),
                message: "未检测到 NVIDIA 显卡显存信息，无法估算显存分层：nvidia-smi 无返回".into(),
                summary: String::new(),
            };
        }
        let ctx_text = normalize_count(&self.launch.get("max-context"));
        let mut ctx: i64 = 0;
        if let Ok(v) = ctx_text.parse::<i64>() {
            if v > 0 {
                ctx = v;
            }
        }
        if ctx <= 0 {
            ctx = 524288;
        }
        let kv_type = self.launch.get("kv").trim().to_lowercase();
        let vram_reserve = parse_int_setting(&self.launch.get("vram-reserve-mib"), 700);
        let ram_reserve = parse_int_setting(&self.launch.get("ram-reserve-mib"), 2048);
        let kv_resident = parse_int_setting(&self.launch.get("kv-resident"), 0);
        let vram_used = self.mon.vram_used_mib;
        let ram_total_u = if self.mon.ram_total > 0 { self.mon.ram_total } else { total_ram_bytes() };
        let ram_total = ram_total_u as i64;
        let used = self.mon.ram_used.min(ram_total_u) as i64;
        let ram_avail = (ram_total - used).max(0);
        let res = crate::planner::plan(
            &pack,
            ctx,
            &kv_type,
            self.mon.vram_total_mib,
            vram_used,
            ram_total,
            ram_avail,
            vram_reserve,
            ram_reserve,
            &self.launch.get("expert-cache"),
            kv_resident,
        );
        if !res.ok {
            return PlanStripData {
                level: "warn".into(),
                title: "资源规划".into(),
                message: res.error_text,
                summary: String::new(),
            };
        }
        let mut title = format!("资源规划 · {}", res.title);
        if res.title.is_empty() {
            title = "资源规划".into();
        }
        let mut message = res.message.clone();
        if !res.tips.is_empty() {
            message.push_str("　建议：");
            message.push_str(&res.tips.join("；"));
        }
        let mut sb = String::new();
        sb.push_str(&format!(
            "显卡 {:.1} GB：固定 {:.1} GiB + KV {:.1} GiB",
            res.vram_total_gib, res.fixed_gib, res.kv_gib
        ));
        if res.expert_count > 0 {
            sb.push_str(&format!(
                " + 专家 {}/{} 个（{:.1} GiB）",
                res.experts_gpu,
                res.expert_count,
                res.experts_gpu as f64 * res.per_expert_gib
            ));
        }
        sb.push_str(&format!(
            " ｜ 内存：专家 {} 个（{:.1} GiB）",
            res.experts_ram,
            res.experts_ram as f64 * res.per_expert_gib
        ));
        if res.experts_file > 0 {
            sb.push_str(&format!(" ｜ 读盘专家 {} 个", res.experts_file));
        }
        if !res.expert_cache_note.trim().is_empty() {
            sb.push_str(&format!(" ｜ {}", res.expert_cache_note));
        }
        PlanStripData { level: res.level, title, message, summary: sb }
    }

    pub fn ui_launch(&mut self, ui: &mut egui::Ui) {
        let model_path = self.model_path.trim().to_string();
        let cmd = self.command_preview();
        let ctx = ui.ctx().clone();
        let plan = self.compute_plan(&model_path);
        let (verdict_text, verdict_color) = if model_path.is_empty() {
            ("未选择模型".to_string(), theme::FAINT)
        } else {
            let info = get_model_info(&model_path);
            let nv = NvidiaInfo {
                found: self.mon.has_gpu,
                name: self.mon.gpu_name.clone(),
                vram_mib: self.mon.vram_total_mib,
                count: self.mon.gpu_count,
                ..Default::default()
            };
            let ram = if self.mon.ram_total > 0 { self.mon.ram_total } else { total_ram_bytes() };
            let v = model_verdict(&info, &nv, ram);
            let c = match v.status {
                CheckStatus::Fail => theme::ERR,
                CheckStatus::Warn => theme::WARN,
                _ => theme::OK,
            };
            (v.detail, c)
        };

        let mut start_srv = false;
        let mut save_params = false;
        let mut reset_default = false;
        let mut low_preset = false;
        let mut rec_preset = false;
        let mut copy_cmd = false;
        let mut export_json = false;
        let mut open_models = false;
        let mut open_model_dir = false;
        let mut gpu_dialog = false;

        let params_all = build();
        let q = self.launch_search.trim().to_lowercase();
        let matches = |p: &Param| {
            q.is_empty()
                || p.label.to_lowercase().contains(&q)
                || p.key.to_lowercase().contains(&q)
                || p.hint.to_lowercase().contains(&q)
        };
        if !q.is_empty() && !params_all.iter().any(|p| p.group == self.launch_group && matches(p)) {
            if let Some(first) = params_all.iter().find(|p| matches(p)) {
                self.launch_group = first.group.to_string();
            }
        }
        let group = self.launch_group.clone();
        let filtered: Vec<Param> = params_all.iter().filter(|p| p.group == group && matches(p)).cloned().collect();

        let w = ui.available_width();
        let h = ui.available_height();
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let top_h = 66.0_f32;
        let plan_h = 78.0_f32;
        let cmd_h = 74.0_f32;
        let bottom_h = 100.0_f32;
        let params_h = (h - top_h - plan_h - cmd_h - bottom_h).max(120.0);

        // ---- 顶部两行：当前模型 / 参数搜索 ----
        ui.allocate_ui_with_layout(egui::vec2(w, top_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 2 })
                .show(ui, |ui| {
                    let cw = ui.available_width();
                    let col_label = 76.0_f32;
                    let col2 = 112.0_f32;
                    let col3 = 92.0_f32;
                    let col4 = 100.0_f32;
                    let flex = (cw - col_label - col2 - col3 - col4).max(60.0);
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    // 行 0
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 28.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(4.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_label - 4.0, 28.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(RichText::new("当前模型").size(12.5).color(theme::TEXT));
                                },
                            );
                            readonly_box(ui, &model_path, flex - 6.0, 26.0, theme::INSET);
                            ui.add_space(3.0);
                            if theme::button(ui, "模型列表…", theme::Btn::Normal, true, col2 - 6.0, 26.0).clicked() {
                                open_models = true;
                            }
                            ui.add_space(3.0);
                            if theme::button(ui, "模型目录", theme::Btn::Normal, true, col3 - 6.0, 26.0).clicked() {
                                open_model_dir = true;
                            }
                            ui.add_space(3.0);
                            if theme::button(ui, "推荐预设", theme::Btn::Normal, true, col4 - 6.0, 26.0).clicked() {
                                rec_preset = true;
                            }
                        },
                    );
                    // 行 1
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 28.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(4.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_label - 4.0, 28.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(RichText::new("参数搜索").size(12.5).color(theme::TEXT));
                                },
                            );
                            let search_w = flex + col2 + col3 - 6.0;
                            ui.allocate_ui_with_layout(
                                egui::vec2(search_w, 28.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    theme::text_input(ui, &mut self.launch_search, search_w - 2.0, "");
                                },
                            );
                            ui.add_space(3.0);
                            if theme::button(ui, "清除", theme::Btn::Normal, true, col4 - 6.0, 26.0).clicked() {
                                self.launch_search.clear();
                            }
                        },
                    );
                });
        });

        // ---- 参数列表（带边框的三列表格） ----
        let (prect, _) = ui.allocate_exact_size(egui::vec2(w, params_h), egui::Sense::hover());
        {
            let p = ui.painter();
            p.rect_filled(prect, 6.0, theme::BASE);
            p.rect_stroke(
                prect.shrink(0.5),
                6.0,
                egui::Stroke::new(1.0_f32, theme::LINE),
                egui::StrokeKind::Inside,
            );
        }
        let inner = prect.shrink2(egui::vec2(1.0, 1.0));
        let mut sui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        sui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let launch = &mut self.launch;
        egui::ScrollArea::vertical()
            .id_salt("launch_params")
            .auto_shrink([false, false])
            .show(&mut sui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                egui::Frame::new()
                    .inner_margin(egui::Margin { left: 10, right: 10, top: 8, bottom: 8 })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        if group == "自定义参数" {
                            let row_w = ui.available_width();
                            ui.add_space(6.0);
                            ui.label(RichText::new("自定义参数").size(13.0).color(theme::TEXT));
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "以下内容会原样追加到 basalt.exe serve 启动命令的末尾（例如 --threads 8 或 --ram-reserve-mib 1024）。\
支持多行，每行一条；不校验参数合法性，请自行确认引擎支持。自定义参数不参与「导出配置 JSON」。",
                                    )
                                    .size(11.5)
                                    .color(theme::FAINT),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);
                            let val = launch.values.entry("custom-args".to_string()).or_default();
                            theme::text_area(
                                ui,
                                val,
                                (row_w - 8.0).max(120.0),
                                8,
                                "每行一个参数，例如：\n--ram-reserve-mib 1024\n--threads 8",
                            );
                            ui.add_space(8.0);
                            let extra = val.clone();
                            let mut parts: Vec<&str> = Vec::new();
                            for line in extra.lines() {
                                let t = line.trim();
                                if !t.is_empty() {
                                    parts.push(t);
                                }
                            }
                            if parts.is_empty() {
                                ui.label(RichText::new("当前未设置自定义参数。").size(11.5).color(theme::FAINT));
                            } else {
                                ui.label(
                                    RichText::new(format!("将追加到启动命令末尾：{}", parts.join(" ")))
                                        .size(11.5)
                                        .color(theme::OK),
                                );
                                ui.add_space(6.0);
                                if theme::button(ui, "清空", theme::Btn::Normal, true, 64.0, 26.0).clicked() {
                                    val.clear();
                                }
                            }
                            ui.add_space(4.0);
                        } else {
                        for p in &filtered {
                            let row_w = ui.available_width();
                            let (row_rect, _) =
                                ui.allocate_exact_size(egui::vec2(row_w, 36.0), egui::Sense::hover());
                            let x0 = row_rect.left();
                            let y0 = row_rect.top();
                            ui.painter().text(
                                egui::pos2(x0 + 4.0, y0 + 13.0),
                                egui::Align2::LEFT_CENTER,
                                p.label,
                                theme::text_font(12.5),
                                theme::TEXT,
                            );
                            let ctrl_rect = egui::Rect::from_min_size(
                                egui::pos2(x0 + 176.0, y0 + 5.0),
                                egui::vec2(232.0, 26.0),
                            );
                            let mut cui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(ctrl_rect)
                                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                            );
                            cui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                            match p.kind {
                                Kind::Switch => {
                                    let mut on = launch.is_on(p.key);
                                    if theme::checkbox(&mut cui, &mut on, "启用").changed() {
                                        launch.set_switch(p.key, on);
                                    }
                                }
                                Kind::Combo => {
                                    let val = launch.values.entry(p.key.to_string()).or_default();
                                    combo_edit(&mut cui, p.key, val, p.options, 232.0);
                                }
                                Kind::Int | Kind::Num | Kind::Multi | Kind::Path | Kind::Text => {
                                    let val = launch.values.entry(p.key.to_string()).or_default();
                                    theme::text_input(&mut cui, val, 232.0, "");
                                }
                            }
                            if !p.hint.is_empty() {
                                let hx = x0 + 176.0 + 232.0 + 8.0;
                                let hw = (row_rect.right() - hx - 4.0).max(10.0);
                                let hclip = egui::Rect::from_min_max(
                                    egui::pos2(hx, y0),
                                    egui::pos2(hx + hw, y0 + 36.0),
                                );
                                let hp = ui.painter_at(hclip);
                                let hf = theme::text_font(11.0);
                                let clipped = ellipsize_text(&hp, p.hint, &hf, hw);
                                hp.text(
                                    egui::pos2(hx, y0 + 18.0),
                                    egui::Align2::LEFT_CENTER,
                                    clipped,
                                    hf,
                                    theme::FAINT,
                                );
                            }
                        }
                        }
                    });
            });

        // ---- 资源规划条 ----
        ui.allocate_ui_with_layout(egui::vec2(w, plan_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 3, bottom: 3 })
                .show(ui, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 72.0),
                        egui::Sense::click(),
                    );
                    let p = ui.painter_at(rect);
                    let r = rect.shrink(0.5);
                    p.rect_filled(r, 8.0, theme::INSET);
                    p.rect_stroke(
                        r,
                        8.0,
                        egui::Stroke::new(1.0_f32, theme::LINE),
                        egui::StrokeKind::Inside,
                    );
                    let accent = match plan.level.as_str() {
                        "ok" => theme::OK,
                        "warn" => theme::WARN,
                        "fail" => theme::ERR,
                        _ => theme::ACCENT,
                    };
                    p.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 6.0, rect.top() + 10.0),
                            egui::vec2(3.0, (rect.height() - 20.0).max(4.0)),
                        ),
                        1.0,
                        accent,
                    );
                    let text_w = (rect.width() - 26.0).max(10.0);
                    let title_font = theme::bold_font(12.3);
                    let t = ellipsize_text(&p, &plan.title, &title_font, text_w);
                    p.text(
                        egui::pos2(rect.left() + 16.0, rect.top() + 15.5),
                        egui::Align2::LEFT_CENTER,
                        t,
                        title_font,
                        accent,
                    );
                    let body_font = theme::text_font(11.7);
                    let m = ellipsize_text(&p, &plan.message, &body_font, text_w);
                    p.text(
                        egui::pos2(rect.left() + 16.0, rect.top() + 36.0),
                        egui::Align2::LEFT_CENTER,
                        m,
                        body_font,
                        theme::TEXT,
                    );
                    if !plan.summary.is_empty() {
                        let sf = theme::text_font(11.0);
                        let s = ellipsize_text(&p, &plan.summary, &sf, text_w);
                        p.text(
                            egui::pos2(rect.left() + 16.0, rect.top() + 56.5),
                            egui::Align2::LEFT_CENTER,
                            s,
                            sf,
                            theme::FAINT,
                        );
                    }
                    resp.context_menu(|ui| {
                        if theme::button(ui, "复制资源规划", theme::Btn::Normal, true, 0.0, 26.0).clicked() {
                            let mut txt = String::new();
                            txt.push_str(&plan.title);
                            txt.push('\n');
                            if !plan.message.is_empty() {
                                txt.push_str(&plan.message);
                                txt.push('\n');
                            }
                            if !plan.summary.is_empty() {
                                txt.push_str(&plan.summary);
                                txt.push('\n');
                            }
                            ui.ctx().copy_text(txt.trim_end().to_string());
                            ui.close_menu();
                        }
                    });
                });
        });

        // ---- 启动命令 ----
        ui.allocate_ui_with_layout(egui::vec2(w, cmd_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 2, bottom: 2 })
                .show(ui, |ui| {
                    let cw = ui.available_width();
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 20.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new("启动命令").size(11.5).color(theme::MUTED));
                        },
                    );
                    let bh = (ui.available_height()).max(24.0);
                    cmd_box(ui, &cmd, cw, bh);
                });
        });

        // ---- 底部按钮行 ----
        ui.allocate_ui_with_layout(egui::vec2(w, bottom_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 6 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 86.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                            ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            let mk = |ui: &mut egui::Ui, text: &str, kind: theme::Btn| -> egui::Response {
                                let tw = ui
                                    .fonts(|f| {
                                        f.layout_no_wrap(
                                            text.to_owned(),
                                            egui::FontId::proportional(12.5),
                                            theme::TEXT,
                                        )
                                        .size()
                                        .x
                                    });
                                theme::button(ui, text, kind, true, tw + 12.0, 28.0)
                            };
                            if mk(ui, "启动服务器", theme::Btn::Primary).clicked() {
                                start_srv = true;
                            }
                            if mk(ui, "复制命令", theme::Btn::Normal).clicked() {
                                copy_cmd = true;
                            }
                            if mk(ui, "导出配置 JSON…", theme::Btn::Normal).clicked() {
                                export_json = true;
                            }
                            if mk(ui, "保存参数", theme::Btn::Normal).clicked() {
                                save_params = true;
                            }
                            if mk(ui, "恢复默认", theme::Btn::Normal).clicked() {
                                reset_default = true;
                            }
                            if mk(ui, "8GB 显存预设", theme::Btn::Normal).clicked() {
                                low_preset = true;
                            }
                            if mk(ui, "多卡配置…", theme::Btn::Normal).clicked() {
                                gpu_dialog = true;
                            }
                            theme::checkbox(ui, &mut self.launch.use_python, "使用引擎 .venv Python");
                            theme::checkbox(ui, &mut self.launch.mock, "Mock 引擎（不加载模型）");
                            ui.add(egui::Label::new(RichText::new(&verdict_text).size(11.5).color(verdict_color)).wrap());
                            });
                        },
                    );
                });
        });

        // 多显卡配置对话框（对齐 VB GpuConfigDialog）
        if self.show_gpu_cfg {
            let mut open = true;
            let mut close_cancel = false;
            let mut auto_select = false;
            let mut save = false;
            let mut role_click: Option<(usize, u8)> = None;
            let verifying = self.gpu_cfg_verifying;
            egui::Window::new("多显卡配置")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(560.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.set_width(540.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("为每张显卡选择角色，或点「自动选择」。").size(13.0).color(theme::TEXT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::button(ui, "自动选择", theme::Btn::Normal, !verifying, 92.0, 28.0).clicked() {
                                auto_select = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let single = self.gpu_cards.len() == 1;
                    let labels = ["主卡", "副卡", "停用"];
                    egui::ScrollArea::vertical().id_salt("gpu_cfg_cards").max_height(300.0).show(ui, |ui| {
                        for i in 0..self.gpu_cards.len() {
                            let card = self.gpu_cards[i].clone();
                            let st = self.gpu_cfg_states.get(i).copied().unwrap_or(0);
                            egui::Frame::new()
                                .fill(theme::INSET)
                                .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
                                .corner_radius(egui::CornerRadius::same(8))
                                .inner_margin(egui::Margin {
                                    left: 12,
                                    right: 12,
                                    top: 8,
                                    bottom: 8,
                                })
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(format!("GPU {}", card.index)).size(11.0).color(theme::FAINT));
                                            ui.label(RichText::new(&card.name).font(theme::bold_font(12.5)).color(theme::TEXT));
                                            let mut detail = if card.vram_mib <= 0 {
                                                "显存未知".to_string()
                                            } else if card.vram_mib >= 1024 {
                                                format!("{:.1} GB", card.vram_mib as f64 / 1024.0)
                                            } else {
                                                format!("{} MiB", card.vram_mib)
                                            };
                                            if !card.compute_cap.trim().is_empty() {
                                                detail.push_str(&format!(" · sm_{}", card.compute_cap));
                                            }
                                            ui.label(RichText::new(detail).size(11.0).color(theme::FAINT));
                                        });
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            for j in (0..3usize).rev() {
                                                let active_state: u8 = match j {
                                                    0 => 1,
                                                    1 => 2,
                                                    _ => 0,
                                                };
                                                let active = st == active_state;
                                                let enabled = !single || j == 0;
                                                let kind = if active { theme::Btn::Primary } else { theme::Btn::Normal };
                                                if theme::button(ui, labels[j], kind, enabled && !verifying, 68.0, 28.0).clicked() {
                                                    role_click = Some((i, j as u8));
                                                }
                                            }
                                        });
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    });
                    ui.add_space(4.0);
                    let enabled_count = self.gpu_cfg_enabled_count();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(RichText::new("多卡模式").size(12.5).color(theme::TEXT));
                        if enabled_count >= 2 {
                            let opts = ["peer", "split", "tensor"];
                            let mut idx = self.gpu_cfg_mode.min(2);
                            if widgets::dropdown(ui, "gpu_cfg_mode", &mut idx, &opts, 120.0, 26.0, !verifying) {
                                self.gpu_cfg_mode = idx;
                                self.gpu_cfg_status = format!("已启用 {} 张显卡，模式 {}。", enabled_count, opts[idx]);
                                self.gpu_cfg_status_err = false;
                            }
                        } else {
                            let opts = [""];
                            let mut idx = 0usize;
                            widgets::dropdown(ui, "gpu_cfg_mode_off", &mut idx, &opts, 120.0, 26.0, false);
                        }
                        ui.label(RichText::new("两张以上显卡时必填；单卡自动留空").size(11.0).color(theme::FAINT));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            let hint = if single {
                                "单卡模式：本卡固定主卡，保存前会验证。"
                            } else {
                                "主卡负责调度；副卡分担显存；保存前会通过引擎验证。"
                            };
                            ui.label(RichText::new(hint).size(11.0).color(theme::FAINT));
                            let sc = if self.gpu_cfg_status_err { theme::ERR } else { theme::FAINT };
                            ui.label(RichText::new(&self.gpu_cfg_status).size(11.0).color(sc));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if theme::button(ui, "取消", theme::Btn::Normal, !verifying, 84.0, 28.0).clicked() {
                                close_cancel = true;
                            }
                            if theme::button(ui, "保存", theme::Btn::Primary, !verifying, 84.0, 28.0).clicked() {
                                save = true;
                            }
                        });
                    });
                });
            if !open || close_cancel {
                self.show_gpu_cfg = false;
            } else if auto_select {
                for (i, s) in self.gpu_cfg_states.iter_mut().enumerate() {
                    *s = if i == 0 { 1 } else { 2 };
                }
                self.gpu_cfg_mode = 0;
                self.gpu_cfg_update();
            } else if let Some((pos, role)) = role_click {
                self.gpu_cfg_role_clicked(pos, role);
            } else if save {
                self.gpu_cfg_save();
            }
        }

        // 应用动作
        if open_models {
            self.page = Page::ModelList;
            self.refresh_models();
        }
        if open_model_dir {
            let dir = self.settings.models_dir.clone();
            let _ = std::fs::create_dir_all(&dir);
            self.open_folder_checked(&dir);
        }
        if gpu_dialog {
            self.gpu_cards = query_gpu_cards();
            if self.gpu_cards.is_empty() {
                self.dialog("多卡配置", "未检测到 NVIDIA 显卡（nvidia-smi 无返回）。");
            } else {
                let cur_gpu = self.launch.get("gpu");
                let cur_mode = self.launch.get("gpu-mode");
                self.gpu_cfg_rx = None;
                self.gpu_cfg_pending = None;
                self.gpu_cfg_verifying = false;
                self.gpu_cfg_init(&cur_gpu, &cur_mode);
                self.show_gpu_cfg = true;
            }
        }
        if low_preset {
            self.launch.apply_low_preset();
        }
        if reset_default {
            let nv = query_nvidia();
            let mut lv = LaunchValues::defaults();
            lv.auto_configure(&nv);
            self.launch = lv;
            self.log(&format!(
                "自动配置：GPU={} 多卡模式={} 上下文={}",
                self.launch.get("gpu"),
                self.launch.get("gpu-mode"),
                self.launch.get("max-context")
            ));
        }
        if rec_preset {
            if model_path.trim().is_empty() {
                self.dialog("推荐预设", "请先在「模型列表」中选择 .basalt 模型。");
            } else {
                let pack = crate::planner::load_pack(&model_path);
                let name = if pack.ok && !pack.name.trim().is_empty() {
                    pack.name.clone()
                } else {
                    Path::new(&model_path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default()
                };
                let nv = query_nvidia();
                let vram_gib = if nv.found { nv.vram_mib as f64 / 1024.0 } else { 0.0 };
                let ram_gib = total_ram_bytes() as f64 / 1073741824.0;
                let rec = suggest_preset(&name, vram_gib, ram_gib);
                if !rec.matched {
                    self.launch.apply_low_preset();
                    self.dialog(
                        "推荐预设",
                        &format!(
                            "当前模型与显卡（{}，{:.1} GB 显存）没有对应的实测预设，已应用通用低显存参数。\n可继续调节参数并观察资源规划提示。",
                            name, vram_gib
                        ),
                    );
                } else {
                    for (k, v) in &rec.settings {
                        self.launch.set(k, v);
                    }
                    let mut msg = format!("{}\n\n{}", rec.label, rec.note);
                    if !rec.measured.is_empty() {
                        msg.push_str(&format!("\n{}", rec.measured));
                    }
                    msg.push_str("\n\n已应用：\n");
                    for (k, v) in &rec.settings {
                        msg.push_str(&format!("  {} = {}\n", k, v));
                    }
                    self.dialog("推荐预设", msg.trim_end());
                }
                let lv = self.launch.clone();
                lv.save(&mut self.store);
                let _ = self.store.save();
            }
        }
        if save_params {
            let lv = self.launch.clone();
            lv.save(&mut self.store);
            let _ = self.store.save();
            let mp = self.model_path.trim().to_string();
            if !mp.is_empty() && Path::new(&mp).is_file() {
                self.settings.last_model = mp;
                self.save_config();
            }
            self.log("启动参数已保存");
            self.dialog("保存", &format!("参数已保存到 {}", config_path().display()));
        }
        if copy_cmd {
            ctx.copy_text(self.command_preview());
        }
        if export_json {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON 配置 (*.json)", &["json"])
                .set_file_name("basalt_config.json")
                .save_file()
            {
                let v = self.launch.export_json(&self.model_path);
                match serde_json::to_string(&v)
                    .map_err(|e| e.to_string())
                    .and_then(|s| std::fs::write(&path, s).map_err(|e| e.to_string()))
                {
                    Ok(_) => self.dialog("导出配置", &format!("已导出 {}", path.display())),
                    Err(e) => self.dialog("导出失败", &e),
                }
            }
        }
        if start_srv {
            if self.start_model_server() {
                self.page = Page::Run;
            }
        }
    }
}

// ---------------- 运行日志 ----------------

impl BasaltApp {
    pub fn ui_run(&mut self, ui: &mut egui::Ui) {
        let mut start = false;
        let mut stop = false;
        let mut mock = false;
        let mut open_web_flag = false;
        let mut health = false;
        let mut clear_log = false;
        let mut save_log = false;
        let mut open_logdir = false;
        let mut send_chat = false;

        let w = ui.available_width();
        let h = ui.available_height();
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let top_h = 94.0_f32;
        let chat_h = 128.0_f32;
        let log_h = (h - top_h - chat_h).max(80.0);

        // ---- 顶部：状态 / API 地址 / 按钮行 ----
        ui.allocate_ui_with_layout(egui::vec2(w, top_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 4 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let cw = ui.available_width();
                    // 状态（高 26）
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 26.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new(&self.srv_status).size(14.7).strong().color(self.srv_status_color));
                        },
                    );
                    // API 地址（高 20）
                    let url_text = if self.running || self.mon.engine.online || self.external_pid > 0 {
                        format!("API: {}/v1", self.base_url())
                    } else {
                        "API: -".to_string()
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 20.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new(&url_text).size(11.5).color(theme::FAINT));
                        },
                    );
                    // 按钮行（高 34）
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 34.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let mk = |ui: &mut egui::Ui, text: &str, kind: theme::Btn, enabled: bool| -> egui::Response {
                                let tw = ui.fonts(|f| {
                                    f.layout_no_wrap(
                                        text.to_owned(),
                                        egui::FontId::proportional(12.5),
                                        theme::TEXT,
                                    )
                                    .size()
                                    .x
                                });
                                theme::button(ui, text, kind, enabled, tw + 16.0, 28.0)
                            };
                            if mk(ui, "启动服务器", theme::Btn::Primary, !self.running || crate::smart::sleeping()).clicked() {
                                start = true;
                            }
                            if mk(ui, "停止", theme::Btn::Normal, self.running).clicked() {
                                stop = true;
                            }
                            if mk(ui, "打开网页", theme::Btn::Normal, true).clicked() {
                                open_web_flag = true;
                            }
                            if mk(ui, "Mock 测试", theme::Btn::Normal, true).clicked() {
                                mock = true;
                            }
                            if mk(ui, "健康检查", theme::Btn::Normal, true).clicked() {
                                health = true;
                            }
                            if mk(ui, "清空日志", theme::Btn::Normal, true).clicked() {
                                clear_log = true;
                            }
                            ui.add_space(6.0);
                            ui.label(RichText::new("过滤").size(12.0).color(theme::TEXT));
                            ui.add_space(2.0);
                            theme::text_input(ui, &mut self.log_filter, 150.0, "");
                            ui.add_space(2.0);
                            if mk(ui, "保存日志", theme::Btn::Normal, true).clicked() {
                                save_log = true;
                            }
                            if mk(ui, "日志目录", theme::Btn::Normal, true).clicked() {
                                open_logdir = true;
                            }
                            theme::checkbox(ui, &mut self.log_auto_scroll, "自动滚动");
                        },
                    );
                });
        });

        // ---- 日志卡 ----
        ui.allocate_ui_with_layout(egui::vec2(w, log_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            theme::card(ui, egui::Margin { left: 12, right: 12, top: 10, bottom: 12 }, |ui| {
                let inner_h = (log_h - 22.0).max(30.0);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), inner_h), egui::Sense::hover());
                let text = self.log_text();
                {
                    let p = ui.painter();
                    p.rect_filled(rect, 6.0, theme::INSET);
                    p.rect_stroke(
                        rect,
                        6.0,
                        egui::Stroke::new(1.0_f32, theme::LINE_SOFT),
                        egui::StrokeKind::Inside,
                    );
                    if text.is_empty() {
                        p.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "暂无日志，启动服务器后这里会实时输出引擎日志。",
                            theme::text_font(12.0),
                            theme::FAINT,
                        );
                    }
                }
                let mut lui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.shrink2(egui::vec2(8.0, 6.0)))
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                );
                let auto = self.log_auto_scroll;
                egui::ScrollArea::vertical()
                    .id_salt("run_log_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(auto)
                    .show(&mut lui, |ui| {
                        if !text.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new(text).monospace().size(12.0).color(theme::MUTED))
                                    .wrap()
                                    .selectable(true),
                            );
                        }
                    });
            });
        });

        // ---- 测试对话（高 128） ----
        ui.allocate_ui_with_layout(egui::vec2(w, chat_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            egui::Frame::new()
                .inner_margin(egui::Margin { left: 8, right: 8, top: 2, bottom: 6 })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let cw = ui.available_width();
                    let col_send = 110.0_f32;
                    let rest = (cw - col_send).max(100.0);
                    let col_prompt = (rest * 0.46).floor();
                    let col_ans = (rest - col_prompt).max(60.0);
                    // 标题行（高 22）
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_prompt + col_send, 22.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new("测试对话（发给 /v1/chat/completions）")
                                            .size(12.0)
                                            .color(theme::TEXT),
                                    );
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_ans, 22.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(RichText::new("模型回复").size(12.0).color(theme::TEXT));
                                },
                            );
                        },
                    );
                    let body_h = (ui.available_height()).max(40.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(cw, body_h),
                        egui::Layout::left_to_right(egui::Align::TOP),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            // 输入框
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_prompt, body_h),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::vec2(col_prompt, body_h),
                                        egui::Sense::hover(),
                                    );
                                    {
                                        let p = ui.painter();
                                        p.rect_filled(r, 6.0, theme::INSET);
                                    }
                                    let mut cui = ui.new_child(
                                        egui::UiBuilder::new()
                                            .max_rect(r.shrink2(egui::vec2(7.0, 5.0)))
                                            .layout(egui::Layout::top_down(egui::Align::LEFT)),
                                    );
                                    cui.add(
                                        egui::TextEdit::multiline(&mut self.api_prompt)
                                            .frame(false)
                                            .desired_width(f32::INFINITY)
                                            .desired_rows(1)
                                            .margin(egui::Margin::same(0))
                                            .font(theme::text_font(12.5))
                                            .text_color(theme::TEXT),
                                    );
                                },
                            );
                            // 发送按钮
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_send, body_h),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.add_space(6.0);
                                        if theme::button(
                                            ui,
                                            "发送",
                                            theme::Btn::Normal,
                                            !self.api_busy,
                                            col_send - 12.0,
                                            body_h - 12.0,
                                        )
                                        .clicked()
                                        {
                                            send_chat = true;
                                        }
                                    });
                                },
                            );
                            // 模型回复
                            ui.allocate_ui_with_layout(
                                egui::vec2(col_ans, body_h),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::vec2(col_ans, body_h),
                                        egui::Sense::hover(),
                                    );
                                    {
                                        let p = ui.painter();
                                        p.rect_filled(r, 6.0, theme::INSET);
                                    }
                                    let mut cui = ui.new_child(
                                        egui::UiBuilder::new()
                                            .max_rect(r.shrink2(egui::vec2(8.0, 6.0)))
                                            .layout(egui::Layout::top_down(egui::Align::LEFT)),
                                    );
                                    let ans = self.api_answer.clone();
                                    egui::ScrollArea::vertical()
                                        .id_salt("run_answer_scroll")
                                        .auto_shrink([false, false])
                                        .show(&mut cui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(ans).size(12.5).color(theme::TEXT),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                        });
                                },
                            );
                        },
                    );
                });
        });

        // 应用动作
        if send_chat {
            self.run_api_test();
        }
        if clear_log {
            self.log_lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        if open_logdir {
            self.open_folder_checked(&log_dir());
        }
        if save_log {
            let (y, mo, d, h, mi, _s) = crate::selfcheck::local_now();
            let name = format!("basalt-server-{:04}{:02}{:02}-{:02}{:02}.log", y, mo, d, h, mi);
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("日志文件 (*.log)", &["log"])
                .add_filter("文本文件 (*.txt)", &["txt"])
                .set_file_name(&name)
                .save_file()
            {
                let content = self.log_lines.lock().unwrap_or_else(|e| e.into_inner()).join("\r\n");
                match std::fs::write(&path, content) {
                    Ok(_) => {
                        self.srv_status = format!("日志已保存：{}", path.display());
                        self.srv_status_color = theme::OK;
                    }
                    Err(e) => self.dialog("提示", &format!("保存日志失败：{}", e)),
                }
            }
        }
        if health {
            self.run_health_check();
        }
        if mock {
            if !self.settings.engine_installed() {
                self.dialog("提示", "尚未安装 Basalt 引擎，Mock 测试也需要引擎的 Python 服务器。请先到「一键安装」页安装。");
                self.page = Page::Download;
            } else {
                let mut port = self.settings.default_port;
                while !port_free(port) && port < self.settings.default_port + 20 {
                    port += 1;
                }
                self.host = LOOPBACK_HOST.into();
                self.port = port;
                self.update_monitor_cfg();
                let mut args = format!("serve --mock-engine --host {} --port {}", LOOPBACK_HOST, port);
                let py = self.settings.venv_python();
                if Path::new(&py).is_file() {
                    args.push_str(&format!(" --python {}", quote(&py)));
                }
                self.start_server(&args);
            }
        }
        if start {
            if crate::smart::sleeping() {
                crate::smart::wake();
            } else if !self.settings.engine_installed() {
                self.dialog("提示", "尚未安装 Basalt 引擎，请先到「一键安装」页安装。");
                self.page = Page::Download;
            } else if self.build_command_args().is_empty() {
                self.dialog("提示", "请先在「启动参数」页选择模型，或勾选 Mock 引擎。");
                self.page = Page::Launch;
            } else {
                self.start_model_server();
            }
        }
        if stop {
            self.stop_server();
        }
        if open_web_flag {
            let url = format!("{}/", self.base_url());
            if let Err(e) = open_web(&url, &self.settings.web_open_mode) {
                self.push_log(&format!("打开网页失败：{}", e));
            }
        }
    }
}

// ---------------- 设置 ----------------

fn set_num<T: egui::emath::Numeric>(ui: &mut egui::Ui, val: &mut T, min: T, max: T, width: f32) -> bool {
    let r = theme::num_edit(ui, width, |ui| {
        ui.add(egui::DragValue::new(val).range(min..=max).speed(1.0))
    });
    r.changed()
}

fn settings_row<R>(
    ui: &mut egui::Ui,
    w: f32,
    c0: f32,
    c2: f32,
    h: f32,
    label: &str,
    ctrl_h: f32,
    ctrl_add: impl FnOnce(&mut egui::Ui) -> R,
    btn_add: impl FnOnce(&mut egui::Ui),
) -> R {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    {
        let p = ui.painter_at(rect);
        let f = theme::text_font(12.5);
        let t = ellipsize_text(&p, label, &f, (c0 - 8.0).max(20.0));
        p.text(
            egui::pos2(rect.left(), rect.center().y),
            egui::Align2::LEFT_CENTER,
            t,
            f,
            theme::TEXT,
        );
    }
    let c1 = (w - c0 - c2).max(40.0);
    let y = rect.top() + (h - ctrl_h) * 0.5;
    let ctrl = egui::Rect::from_min_size(
        egui::pos2(rect.left() + c0 + 2.0, y),
        egui::vec2((c1 - 4.0).max(20.0), ctrl_h),
    );
    let right = egui::Rect::from_min_size(
        egui::pos2(rect.left() + c0 + c1 + 2.0, y),
        egui::vec2((c2 - 4.0).max(20.0), ctrl_h),
    );
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    row_ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let out = {
        let mut cui = row_ui.new_child(
            egui::UiBuilder::new()
                .max_rect(ctrl)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        cui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        ctrl_add(&mut cui)
    };
    {
        let mut bui = row_ui.new_child(
            egui::UiBuilder::new()
                .max_rect(right)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        bui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        btn_add(&mut bui);
    }
    out
}

fn settings_section(ui: &mut egui::Ui, w: f32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 34.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.text(
        egui::pos2(rect.left(), rect.bottom() - 2.0),
        egui::Align2::LEFT_BOTTOM,
        text,
        theme::bold_font(12.5),
        theme::ACCENT,
    );
}

impl BasaltApp {
    pub fn ui_settings(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let mut save = false;
        let mut about = false;
        let mut gen_key = false;
        let mut browse_root = false;
        let mut browse_engine = false;
        let mut browse_models = false;
        let mut clear_search = false;

        let hf_state_id = egui::Id::new("settings_hf_state");
        let (mut hf_idx, mut hf_custom) = ui
            .data(|d| d.get_temp::<(usize, String)>(hf_state_id))
            .unwrap_or_else(|| {
                let ep = self.settings.hf_endpoint.trim().trim_end_matches('/').to_string();
                if ep.eq_ignore_ascii_case(HF_MIRROR) {
                    (0usize, String::new())
                } else if ep.eq_ignore_ascii_case(HF_OFFICIAL) {
                    (1usize, String::new())
                } else {
                    (2usize, ep)
                }
            });

        let q = self.settings_search.trim().to_lowercase();
        let hit = |label: &str, extras: &[&str]| -> bool {
            if q.is_empty() {
                return true;
            }
            if label.to_lowercase().contains(&q) {
                return true;
            }
            extras.iter().any(|t| t.to_lowercase().contains(&q))
        };

        const HF_OPTS: [&str; 3] = [
            "hf-mirror（推荐，国内可用）",
            "huggingface.co（官方）",
            "自定义 URL",
        ];
        const API_OPTS: [&str; 2] = [
            "0.0.0.0（所有网卡，局域网可访问）",
            "127.0.0.1（仅本机）",
        ];
        const WEB_OPTS: [&str; 2] = ["默认浏览器", "Edge 应用窗口（无地址栏）"];

        let timeout_str = self.settings.timeout_sec.to_string();
        let port_str = self.settings.default_port.to_string();

        // 过滤：哪些行显示
        let show_root = hit("安装根目录", &[&self.settings.root_dir]);
        let show_engine = hit("引擎目录", &[&self.settings.engine_dir]);
        let show_models = hit("模型目录", &[&self.settings.models_dir]);
        let show_hf = hit("模型下载源", &HF_OPTS);
        let show_hf_custom = hit("自定义模型源", &[&hf_custom]);
        let show_gh = hit("GitHub 代理", &[&self.settings.github_proxy]);
        let show_proxy = hit("HTTP 代理", &[&self.settings.proxy_url]);
        let show_useproxy = hit("系统代理", &["使用 Windows 系统代理（如 Clash / 系统设置）"]);
        let show_timeout = hit("网络超时（秒）", &[&timeout_str]);
        let show_port = hit("默认端口", &[&port_str]);
        let show_apihost = hit("API 地址", &API_OPTS);
        let show_apikey = hit("API 密钥", &[&self.settings.api_key]);
        let show_apimodel = hit("默认模型", &[&self.settings.api_model]);
        let show_autocheck = hit("启动自检", &["启动时自动检查运行环境"]);
        let show_autostart = hit(
            "开机自启",
            &["随 Windows 启动（写入当前用户 Run 注册表项，并以 --autostart 启动）"],
        );
        let show_autorun = hit("自启行为", &["开机自启时自动加载上次模型并启动服务器"]);
        let show_autoopen = hit("自动打开 WebUI", &["模型加载完成、服务器就绪后自动打开 WebUI"]);
        let show_webmode = hit("WebUI 打开方式", &WEB_OPTS);
        let show_port_sec = q.is_empty() || show_port;
        let show_api_sec = q.is_empty() || show_apihost || show_apikey || show_apimodel;

        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin { left: 22, right: 22, top: 14, bottom: 14 })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        let cw = ui.available_width().max(320.0);
                        let c0 = 172.0_f32;
                        let c2 = 86.0_f32;

                        // 搜索设置（行高 40）
                        settings_row(
                            ui,
                            cw,
                            c0,
                            c2,
                            40.0,
                            "搜索设置",
                            24.0,
                            |cui| {
                                let tw = cui.available_width();
                                theme::text_input(cui, &mut self.settings_search, tw, "");
                            },
                            |bui| {
                                if theme::button(bui, "清除", theme::Btn::Normal, true, 0.0, 24.0).clicked() {
                                    clear_search = true;
                                }
                            },
                        );

                        if show_root {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "安装根目录",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    theme::text_input(cui, &mut self.settings.root_dir, tw, "");
                                },
                                |bui| {
                                    if theme::button(bui, "浏览…", theme::Btn::Normal, true, 0.0, 24.0).clicked() {
                                        browse_root = true;
                                    }
                                },
                            );
                        }
                        if show_engine {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "引擎目录",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    theme::text_input(cui, &mut self.settings.engine_dir, tw, "");
                                },
                                |bui| {
                                    if theme::button(bui, "浏览…", theme::Btn::Normal, true, 0.0, 24.0).clicked() {
                                        browse_engine = true;
                                    }
                                },
                            );
                        }
                        if show_models {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "模型目录",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    theme::text_input(cui, &mut self.settings.models_dir, tw, "");
                                },
                                |bui| {
                                    if theme::button(bui, "浏览…", theme::Btn::Normal, true, 0.0, 24.0).clicked() {
                                        browse_models = true;
                                    }
                                },
                            );
                        }
                        if show_hf {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "模型下载源",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    widgets::dropdown(cui, "set_hf", &mut hf_idx, &HF_OPTS, tw, 24.0, true);
                                },
                                |_| {},
                            );
                        }
                        if show_hf_custom {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "自定义模型源",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    let en = hf_idx == 2;
                                    cui.add_enabled_ui(en, |ui| {
                                        theme::text_input(ui, &mut hf_custom, tw, "https://hf-mirror.com");
                                    });
                                },
                                |_| {},
                            );
                        }
                        if show_gh {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "GitHub 代理",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    theme::text_input(cui, &mut self.settings.github_proxy, tw, "");
                                },
                                |_| {},
                            );
                        }
                        if show_proxy {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "HTTP 代理",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    theme::text_input(cui, &mut self.settings.proxy_url, tw, "");
                                },
                                |_| {},
                            );
                        }
                        if show_useproxy {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "系统代理",
                                24.0,
                                |cui| {
                                    theme::checkbox(
                                        cui,
                                        &mut self.settings.use_system_proxy,
                                        "使用 Windows 系统代理（如 Clash / 系统设置）",
                                    );
                                },
                                |_| {},
                            );
                        }
                        if show_timeout {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "网络超时（秒）",
                                24.0,
                                |cui| {
                                    set_num(cui, &mut self.settings.timeout_sec, 5, 600, 100.0);
                                },
                                |_| {},
                            );
                        }

                        if show_port_sec {
                            settings_section(ui, cw, "端口设置");
                        }
                        if show_port {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "默认端口",
                                24.0,
                                |cui| {
                                    set_num(cui, &mut self.settings.default_port, 1, 65535, 100.0);
                                },
                                |_| {},
                            );
                        }

                        if show_api_sec {
                            settings_section(ui, cw, "API 设置");
                        }
                        if show_apihost {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "API 地址",
                                24.0,
                                |cui| {
                                    let mut idx = if self.settings.api_host.eq_ignore_ascii_case(LOOPBACK_HOST) {
                                        1usize
                                    } else {
                                        0usize
                                    };
                                    let tw = cui.available_width();
                                    if widgets::dropdown(cui, "set_api_host", &mut idx, &API_OPTS, tw, 24.0, true) {
                                        self.settings.api_host = if idx == 1 {
                                            LOOPBACK_HOST.to_string()
                                        } else {
                                            DEFAULT_LISTEN_HOST.to_string()
                                        };
                                    }
                                },
                                |_| {},
                            );
                        }
                        if show_apikey {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "API 密钥",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    theme::text_input(cui, &mut self.settings.api_key, tw, "");
                                },
                                |bui| {
                                    if theme::button(bui, "生成", theme::Btn::Normal, true, 0.0, 24.0).clicked() {
                                        gen_key = true;
                                    }
                                },
                            );
                        }
                        if show_apimodel {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "默认模型",
                                24.0,
                                |cui| {
                                    let tw = cui.available_width();
                                    theme::text_input(cui, &mut self.settings.api_model, tw, "basalt");
                                },
                                |_| {},
                            );
                        }

                        if show_autocheck {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "启动自检",
                                24.0,
                                |cui| {
                                    theme::checkbox(cui, &mut self.settings.auto_check, "启动时自动检查运行环境");
                                },
                                |_| {},
                            );
                        }
                        if show_autostart {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "开机自启",
                                24.0,
                                |cui| {
                                    theme::checkbox(
                                        cui,
                                        &mut self.autostart,
                                        "随 Windows 启动（写入当前用户 Run 注册表项，并以 --autostart 启动）",
                                    );
                                },
                                |_| {},
                            );
                        }
                        if show_autorun {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "自启行为",
                                24.0,
                                |cui| {
                                    theme::checkbox(
                                        cui,
                                        &mut self.settings.auto_start_run,
                                        "开机自启时自动加载上次模型并启动服务器",
                                    );
                                },
                                |_| {},
                            );
                        }
                        if show_autoopen {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "自动打开 WebUI",
                                24.0,
                                |cui| {
                                    theme::checkbox(
                                        cui,
                                        &mut self.settings.auto_open_web,
                                        "模型加载完成、服务器就绪后自动打开 WebUI",
                                    );
                                },
                                |_| {},
                            );
                        }
                        if show_webmode {
                            settings_row(
                                ui,
                                cw,
                                c0,
                                c2,
                                34.0,
                                "WebUI 打开方式",
                                24.0,
                                |cui| {
                                    let mut idx = if self.settings.web_open_mode.eq_ignore_ascii_case("edge") {
                                        1usize
                                    } else {
                                        0usize
                                    };
                                    let tw = cui.available_width();
                                    if widgets::dropdown(cui, "set_web_mode", &mut idx, &WEB_OPTS, tw, 24.0, true) {
                                        self.settings.web_open_mode = if idx == 1 {
                                            "edge".to_string()
                                        } else {
                                            "browser".to_string()
                                        };
                                    }
                                },
                                |_| {},
                            );
                        }

                        // 说明（始终显示）
                        egui::Frame::new()
                            .inner_margin(egui::Margin { left: 0, right: 0, top: 12, bottom: 12 })
                            .show(ui, |ui| {
                                ui.set_max_width(780.0_f32.min(cw));
                                let note = format!(
                                    "GitHub 代理示例：https://gh-proxy.com；留空表示直连 api.github.com（直连失败会自动改用 gh-proxy.com）。\n\
HTTP 代理示例：http://{}:7890。\n\
API 地址固定为 {}（所有网卡）或 {}（仅本机），端口使用上方「默认端口」；保存后同步写入启动参数 --host/--port 并更新对话页地址。API 密钥会同步写入启动参数 --api-key（用于 /v1/* 鉴权）并作为对话页请求密钥；默认模型也会同步到对话页。\n\
开机自启会以 --autostart 参数运行启动器：勾选「自启行为」后自动加载上次模型并启动服务器；勾选「自动打开 WebUI」后可选择在 Edge 无地址栏窗口中打开。\n\
启动器不打包 Basalt 本体，引擎与模型都从这个页面配置的源下载。",
                                    LOOPBACK_HOST, DEFAULT_LISTEN_HOST, LOOPBACK_HOST
                                );
                                ui.add(
                                    egui::Label::new(RichText::new(note).size(12.0).color(theme::FAINT))
                                        .wrap()
                                        .selectable(false),
                                );
                            });

                        // 按钮行（高 44）
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(cw, 44.0), egui::Sense::hover());
                        let mut bui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        bui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                        if theme::button(&mut bui, "保存设置", theme::Btn::Primary, true, 0.0, 28.0).clicked() {
                            save = true;
                        }
                        if theme::button(&mut bui, "关于", theme::Btn::Normal, true, 0.0, 28.0).clicked() {
                            about = true;
                        }
                    });
            });

        ui.data_mut(|d| d.insert_temp(hf_state_id, (hf_idx, hf_custom.clone())));

        if clear_search {
            self.settings_search.clear();
        }
        if browse_root {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                self.settings.root_dir = p.to_string_lossy().to_string();
            }
        }
        if browse_engine {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                self.settings.engine_dir = p.to_string_lossy().to_string();
            }
        }
        if browse_models {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                self.settings.models_dir = p.to_string_lossy().to_string();
            }
        }
        if gen_key {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x1234_5678);
            let mut x = now ^ ((std::process::id() as u64) << 17) ^ 0x9e37_79b9_7f4a_7c15;
            let mut s = String::new();
            for _ in 0..6 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                s.push_str(&format!("{:08x}", (x & 0xffff_ffff) as u32));
            }
            self.settings.api_key = s;
        }
        if about {
            self.about_open = true;
        }
        if save {
            let root = self.settings.root_dir.trim().to_string();
            if root.is_empty() {
                self.dialog("设置", "安装根目录不能为空。");
            } else {
                self.settings.root_dir = root.clone();
                if self.settings.engine_dir.trim().is_empty() {
                    self.settings.engine_dir = format!("{}\\engine", root);
                }
                if self.settings.models_dir.trim().is_empty() {
                    self.settings.models_dir = format!("{}\\models", root);
                }
                self.settings.engine_dir = self.settings.engine_dir.trim().to_string();
                self.settings.models_dir = self.settings.models_dir.trim().to_string();
                self.settings.hf_endpoint = match hf_idx {
                    0 => HF_MIRROR.to_string(),
                    1 => HF_OFFICIAL.to_string(),
                    _ => {
                        let c = hf_custom.trim().trim_end_matches('/').to_string();
                        if c.is_empty() {
                            HF_MIRROR.to_string()
                        } else {
                            c
                        }
                    }
                };
                if self.settings.hf_endpoint.trim().is_empty() {
                    self.settings.hf_endpoint = HF_MIRROR.into();
                }
                self.settings.hf_endpoint = self.settings.hf_endpoint.trim().trim_end_matches('/').to_string();
                self.settings.github_proxy = self.settings.github_proxy.trim().to_string();
                self.settings.proxy_url = self.settings.proxy_url.trim().to_string();
                self.settings.timeout_sec = self.settings.timeout_sec.clamp(5, 600);
                self.settings.default_port = self.settings.default_port.clamp(1, 65535);
                self.settings.api_model = self.settings.api_model.trim().to_string();
                if self.settings.api_model.is_empty() {
                    self.settings.api_model = "basalt".into();
                }
                self.settings.api_key = self.settings.api_key.trim().to_string();
                self.settings.api_host = if self.settings.api_host.eq_ignore_ascii_case(LOOPBACK_HOST) {
                    LOOPBACK_HOST.into()
                } else {
                    DEFAULT_LISTEN_HOST.into()
                };
                self.settings.web_open_mode = if self.settings.web_open_mode.eq_ignore_ascii_case("edge") {
                    "edge".into()
                } else {
                    "browser".into()
                };
                let _ = std::fs::create_dir_all(&self.settings.root_dir);
                let _ = std::fs::create_dir_all(&self.settings.engine_dir);
                let _ = std::fs::create_dir_all(&self.settings.models_dir);

                // 同步启动参数与对话页
                self.launch.set("host", &self.settings.api_host);
                self.launch.set("port", &self.settings.default_port.to_string());
                self.launch.set("api-key", &self.settings.api_key);
                let lv = self.launch.clone();
                lv.save(&mut self.store);
                let client_host = if self.settings.api_host == DEFAULT_LISTEN_HOST {
                    LOOPBACK_HOST.to_string()
                } else {
                    self.settings.api_host.clone()
                };
                self.chat_ui.url = format!("http://{}:{}", client_host, self.settings.default_port);
                self.chat_ui.model = self.settings.api_model.clone();
                self.chat_ui.api_key = self.settings.api_key.clone();
                self.chat_ui.save(&mut self.store);
                self.save_config();
                if !self.running {
                    self.host = LOOPBACK_HOST.into();
                    self.port = self.settings.default_port;
                    self.web_url = format!("http://{}:{}/", self.host, self.port);
                }
                self.update_monitor_cfg();
                self.refresh_models();
                let auto_err = set_autostart(self.autostart);
                self.log("设置已保存");
                self.dialog(
                    "设置",
                    &format!(
                        "设置已保存。\n引擎：{}\n模型：{}",
                        self.settings.engine_dir, self.settings.models_dir
                    ),
                );
                if let Err(e) = auto_err {
                    self.dialog("设置", &format!("开机自启设置失败：{}", e));
                }
            }
        }
    }
}
