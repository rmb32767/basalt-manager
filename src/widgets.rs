//! 自绘列表 / 表格 / 下拉 / 空状态控件：
//! 圆角面板 + 表头 + 悬停/选中动画 + 左侧强调条 + 状态胶囊 + 自定义空状态与加载动画。

use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};

fn pos2(x: f32, y: f32) -> Pos2 {
    Pos2::new(x, y)
}

fn ellipsize(p: &egui::Painter, text: &str, font: &FontId, max_w: f32) -> String {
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

// ---------------- 表格 ----------------

#[derive(Clone)]
pub enum Cell {
    /// 常规文本（TEXT）。
    Text(String),
    /// 次要文本（FAINT）。
    Dim(String),
    /// 着色文本。
    Tone(String, Color32),
    /// 圆角胶囊标签：文字 + 语义色（自动生成浅色底与描边）。
    Pill(String, Color32),
    /// 小圆点 + 文本。
    Dot(String, Color32),
}

pub struct Col {
    pub title: &'static str,
    pub width: f32,
    pub right: bool,
}

pub fn col(title: &'static str, width: f32, right: bool) -> Col {
    Col { title, width, right }
}

pub struct Empty {
    pub title: String,
    pub sub: String,
    pub loading: bool,
}

impl Empty {
    pub fn new(title: impl Into<String>, sub: impl Into<String>) -> Self {
        Empty { title: title.into(), sub: sub.into(), loading: false }
    }
    pub fn loading(title: impl Into<String>, sub: impl Into<String>) -> Self {
        Empty { title: title.into(), sub: sub.into(), loading: true }
    }
}

pub struct TableOpts {
    pub row_h: f32,
    pub header_h: f32,
    pub empty: Option<Empty>,
    pub zebra: bool,
    pub radius: f32,
}

impl Default for TableOpts {
    fn default() -> Self {
        TableOpts { row_h: 30.0, header_h: 28.0, empty: None, zebra: true, radius: 10.0 }
    }
}

impl TableOpts {
    pub fn row_h(mut self, v: f32) -> Self {
        self.row_h = v;
        self
    }
    pub fn header_h(mut self, v: f32) -> Self {
        self.header_h = v;
        self
    }
    pub fn empty(mut self, e: Empty) -> Self {
        self.empty = Some(e);
        self
    }
}

#[derive(Default)]
pub struct TableResp {
    pub clicked: Option<usize>,
    pub double_clicked: Option<usize>,
}

/// 面板底色（与卡片渐变底色区分开的更深内嵌底）。
fn panel_bg() -> Color32 {
    theme::blend(theme::INSET, theme::BASE, 0.35)
}

/// 自绘圆角胶囊；x 为胶囊左边缘，cy 为垂直中心。返回胶囊宽度。
pub fn paint_pill(p: &egui::Painter, x: f32, cy: f32, text: &str, fg: Color32, base: Color32) -> f32 {
    let font = theme::text_font(11.2);
    let galley = p.layout_no_wrap(text.to_string(), font.clone(), fg);
    let tw = galley.size().x;
    let h = 19.0_f32;
    let w = tw + 16.0;
    let rect = Rect::from_min_size(pos2(x, cy - h * 0.5), Vec2::new(w, h));
    let bg = theme::blend(base, fg, 0.15);
    let line = theme::blend(base, fg, 0.38);
    p.rect_filled(rect, 9.5, bg);
    p.rect_stroke(rect, 9.5, Stroke::new(1.0_f32, line), StrokeKind::Inside);
    p.text(
        pos2(rect.center().x, cy),
        Align2::CENTER_CENTER,
        text,
        font,
        theme::lighten(fg, 0.08),
    );
    w
}

/// 自绘旋转加载弧。
pub fn spinner(p: &egui::Painter, center: Pos2, radius: f32, thickness: f32, time: f32, color: Color32) {
    p.circle_stroke(center, radius, Stroke::new(thickness, theme::LINE));
    let a0 = time * 4.5;
    let span = 1.9_f32;
    let n = 20;
    let mut pts: Vec<Pos2> = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let a = a0 + span * (i as f32 / n as f32);
        pts.push(pos2(center.x + radius * a.cos(), center.y + radius * a.sin()));
    }
    p.add(egui::Shape::line(pts, Stroke::new(thickness, color)));
}

fn paint_empty(ui: &mut Ui, rect: Rect, e: &Empty) {
    let cx = rect.center().x;
    let cy = rect.center().y;
    let t = ui.input(|i| i.time) as f32;
    let p = ui.painter_at(rect);
    let tf = theme::text_font(12.5);
    let sf = theme::text_font(11.3);
    // 高度不足时使用紧凑布局：不画插画，只居中显示标题与说明（或小加载弧）
    if rect.height() < 96.0 {
        if e.loading {
            spinner(&p, pos2(cx, cy - 9.0), 8.0, 2.2, t, theme::ACCENT);
            ui.ctx().request_repaint();
            let title = ellipsize(&p, &e.title, &tf, (rect.width() - 32.0).max(40.0));
            p.text(pos2(cx, cy + 12.0), Align2::CENTER_CENTER, title, tf, theme::MUTED);
        } else if e.sub.is_empty() || rect.height() < 44.0 {
            let title = ellipsize(&p, &e.title, &tf, (rect.width() - 32.0).max(40.0));
            p.text(pos2(cx, cy), Align2::CENTER_CENTER, title, tf, theme::MUTED);
        } else {
            let title = ellipsize(&p, &e.title, &tf, (rect.width() - 32.0).max(40.0));
            p.text(pos2(cx, cy - 8.0), Align2::CENTER_CENTER, title, tf, theme::MUTED);
            let sub = ellipsize(&p, &e.sub, &sf, (rect.width() - 40.0).max(40.0));
            p.text(pos2(cx, cy + 10.0), Align2::CENTER_CENTER, sub, sf, theme::FAINT);
        }
        return;
    }
    let top = cy - 38.0;
    if e.loading {
        spinner(&p, pos2(cx, top + 18.0), 13.0, 2.6, t, theme::ACCENT);
        ui.ctx().request_repaint();
    } else {
        // 自绘小表格插画：圆角小卡片 + 表头线 + 两行占位 + 橙色圆点
        let card = Rect::from_center_size(pos2(cx, top + 18.0), Vec2::new(46.0, 32.0));
        p.rect_filled(card, 6.0, theme::blend(theme::INSET, theme::RAISED, 0.4));
        p.rect_stroke(card, 6.0, Stroke::new(1.2_f32, theme::LINE), StrokeKind::Inside);
        p.line_segment(
            [pos2(card.left() + 5.0, card.top() + 10.0), pos2(card.right() - 5.0, card.top() + 10.0)],
            Stroke::new(1.0_f32, theme::LINE),
        );
        for i in 0..2 {
            let y = card.top() + 17.0 + i as f32 * 6.0;
            let w = if i == 0 { 18.0 } else { 12.0 };
            p.line_segment(
                [pos2(card.left() + 5.0, y), pos2(card.left() + 5.0 + w, y)],
                Stroke::new(1.6_f32, theme::LINE),
            );
        }
        p.circle_filled(pos2(card.left() + 8.0, card.top() + 5.0), 1.8, theme::ACCENT);
    }
    let title = ellipsize(&p, &e.title, &tf, (rect.width() - 40.0).max(40.0));
    p.text(pos2(cx, top + 48.0), Align2::CENTER_CENTER, title, tf, theme::MUTED);
    if !e.sub.is_empty() {
        let sub = ellipsize(&p, &e.sub, &sf, (rect.width() - 48.0).max(40.0));
        p.text(pos2(cx, top + 66.0), Align2::CENTER_CENTER, sub, sf, theme::FAINT);
    }
}

/// 自绘数据表格：圆角内嵌面板、表头分隔线、斑马纹、悬停/选中动画、左侧强调条、状态胶囊与空状态。
pub fn table(
    ui: &mut Ui,
    id_salt: &str,
    w: f32,
    h: f32,
    cols: &[Col],
    rows: &[Vec<Cell>],
    selected: Option<usize>,
    opts: TableOpts,
) -> TableResp {
    let mut out = TableResp::default();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let r = opts.radius.min(h * 0.5);
    let panel = rect.shrink(0.5);
    let panel_bg = panel_bg();
    // 列位置（基于面板内缩 4px 的内容宽度）
    let inner_w = (w - 8.0).max(20.0);
    let mut fixed = 0.0_f32;
    let mut flex_n = 0;
    for c in cols {
        if c.width > 0.0 {
            fixed += c.width;
        } else {
            flex_n += 1;
        }
    }
    let flex_w = if flex_n > 0 { ((inner_w - fixed) / flex_n as f32).max(30.0) } else { 0.0 };
    let mut xs: Vec<(f32, f32)> = Vec::with_capacity(cols.len());
    let mut used = 0.0_f32;
    for c in cols {
        let cw = if c.width > 0.0 { c.width } else { flex_w };
        xs.push((used, cw));
        used += cw;
    }
    let hh = opts.header_h.min(h - 10.0).max(18.0);
    let body_top = rect.top() + hh;
    let body = Rect::from_min_max(pos2(rect.left() + 4.0, body_top), pos2(rect.right() - 4.0, rect.bottom() - 4.0));

    {
        let p = ui.painter_at(rect);
        // 面板底与边框
        p.rect_filled(panel, r, panel_bg);
        p.rect_stroke(panel, r, Stroke::new(1.0_f32, theme::LINE_SOFT), StrokeKind::Inside);
        // 表头底（仅顶部圆角）与分隔线
        let head = Rect::from_min_max(panel.min, pos2(panel.right(), rect.top() + hh));
        let head_r = CornerRadius { nw: r as u8, ne: r as u8, sw: 0, se: 0 };
        p.rect_filled(head, head_r, theme::blend(theme::INSET, theme::RAISED, 0.28));
        p.line_segment(
            [pos2(panel.left() + 1.0, rect.top() + hh - 0.5), pos2(panel.right() - 1.0, rect.top() + hh - 0.5)],
            Stroke::new(1.0_f32, theme::LINE),
        );
        // 表头文字
        let hf = theme::bold_font(11.3);
        for (i, c) in cols.iter().enumerate() {
            let (x, cw) = xs[i];
            let left = rect.left() + 4.0 + x;
            let t = ellipsize(&p, c.title, &hf, (cw - 16.0).max(10.0));
            if c.right {
                p.text(pos2(left + cw - 8.0, rect.top() + hh * 0.5), Align2::RIGHT_CENTER, t, hf.clone(), theme::MUTED);
            } else {
                p.text(pos2(left + 8.0, rect.top() + hh * 0.5), Align2::LEFT_CENTER, t, hf.clone(), theme::MUTED);
            }
            if i > 0 {
                p.line_segment(
                    [pos2(left - 1.0, rect.top() + 8.0), pos2(left - 1.0, rect.top() + hh - 8.0)],
                    Stroke::new(1.0_f32, theme::LINE_SOFT),
                );
            }
        }
    }

    if rows.is_empty() {
        if let Some(e) = &opts.empty {
            paint_empty(ui, body, e);
        }
        return out;
    }

    let mut lui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    let row_h = opts.row_h.max(20.0);
    let id_owned = id_salt.to_string();
    egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show(&mut lui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
            let font = theme::text_font(12.0);
            let row_w = ui.available_width();
            for (idx, cells) in rows.iter().enumerate() {
                let (rr, resp) = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::click());
                let is_sel = selected == Some(idx);
                let hover_id = ui.make_persistent_id(("tbl_hov", id_owned.as_str(), idx));
                let ht = ui.ctx().animate_bool_with_time(hover_id, resp.hovered() && !is_sel, 0.10);
                let p = ui.painter_at(rr);
                let zebra_c = if opts.zebra && idx % 2 == 1 {
                    theme::blend(panel_bg, theme::INSET, 0.5)
                } else {
                    panel_bg
                };
                if zebra_c != panel_bg {
                    p.rect_filled(rr, 0.0, zebra_c);
                }
                let pill_rect = rr.shrink2(Vec2::new(2.0, 2.0));
                if ht > 0.0 {
                    p.rect_filled(pill_rect, 6.0, theme::blend(zebra_c, theme::RAISED, 0.9 * ht));
                }
                if is_sel {
                    let sel_bg = theme::blend(panel_bg, theme::ACCENT, 0.16);
                    p.rect_filled(pill_rect, 7.0, sel_bg);
                    p.rect_stroke(
                        pill_rect,
                        7.0,
                        Stroke::new(1.0_f32, theme::blend(panel_bg, theme::ACCENT, 0.42)),
                        StrokeKind::Inside,
                    );
                    let bar_h = (pill_rect.height() - 10.0).max(4.0);
                    let bar = Rect::from_min_size(
                        pos2(pill_rect.left() + 2.5, pill_rect.center().y - bar_h * 0.5),
                        Vec2::new(3.0, bar_h),
                    );
                    p.rect_filled(bar, 1.5, theme::ACCENT);
                }
                // 行分隔线
                if idx + 1 < rows.len() && !is_sel && ht < 0.5 {
                    p.line_segment(
                        [pos2(rr.left() + 10.0, rr.bottom() - 0.5), pos2(rr.right() - 10.0, rr.bottom() - 0.5)],
                        Stroke::new(1.0_f32, theme::blend(zebra_c, theme::LINE_SOFT, 0.55)),
                    );
                }
                let cy = rr.center().y;
                for (i, cell) in cells.iter().enumerate() {
                    if i >= xs.len() {
                        break;
                    }
                    let (x, cw) = xs[i];
                    let col_right = cols[i].right;
                    let left = rr.left() + x;
                    let avail = (cw - 16.0).max(10.0);
                    match cell {
                        Cell::Text(s) => {
                            let t = ellipsize(&p, s, &font, avail);
                            let c = if is_sel { theme::TEXT } else { theme::TEXT };
                            if col_right {
                                p.text(pos2(left + cw - 8.0, cy), Align2::RIGHT_CENTER, t, font.clone(), c);
                            } else {
                                p.text(pos2(left + 8.0, cy), Align2::LEFT_CENTER, t, font.clone(), c);
                            }
                        }
                        Cell::Dim(s) => {
                            let t = ellipsize(&p, s, &font, avail);
                            if col_right {
                                p.text(pos2(left + cw - 8.0, cy), Align2::RIGHT_CENTER, t, font.clone(), theme::FAINT);
                            } else {
                                p.text(pos2(left + 8.0, cy), Align2::LEFT_CENTER, t, font.clone(), theme::FAINT);
                            }
                        }
                        Cell::Tone(s, c) => {
                            let t = ellipsize(&p, s, &font, avail);
                            let cc = if is_sel { theme::lighten(*c, 0.10) } else { *c };
                            if col_right {
                                p.text(pos2(left + cw - 8.0, cy), Align2::RIGHT_CENTER, t, font.clone(), cc);
                            } else {
                                p.text(pos2(left + 8.0, cy), Align2::LEFT_CENTER, t, font.clone(), cc);
                            }
                        }
                        Cell::Pill(s, c) => {
                            if s.is_empty() {
                                continue;
                            }
                            let pf = theme::text_font(11.2);
                            let tw = p.layout_no_wrap(s.clone(), pf, *c).size().x;
                            let pw = tw + 16.0;
                            let px = if col_right { left + cw - 8.0 - pw } else { left + 8.0 };
                            let base = if is_sel { theme::blend(panel_bg, theme::ACCENT, 0.16) } else { zebra_c };
                            paint_pill(&p, px, cy, s, *c, base);
                        }
                        Cell::Dot(s, c) => {
                            let dot_x = left + 8.0 + 3.0;
                            p.circle_filled(pos2(dot_x, cy), 3.0, *c);
                            let t = ellipsize(&p, s, &font, (avail - 12.0).max(8.0));
                            let cc = if is_sel { theme::TEXT } else { theme::blend(theme::TEXT, theme::MUTED, 0.3) };
                            if col_right {
                                p.text(pos2(left + cw - 8.0, cy), Align2::RIGHT_CENTER, t, font.clone(), cc);
                            } else {
                                p.text(pos2(left + 8.0 + 11.0, cy), Align2::LEFT_CENTER, t, font.clone(), cc);
                            }
                        }
                    }
                }
                if resp.clicked() {
                    out.clicked = Some(idx);
                }
                if resp.double_clicked() {
                    out.double_clicked = Some(idx);
                }
                resp.on_hover_cursor(CursorIcon::PointingHand);
            }
            ui.add_space(4.0);
        });
    out
}

// ---------------- 下拉选择 ----------------

/// 自绘下拉选择框（不可编辑）：圆角底 + 悬停/展开描边 + 旋转箭头 + 带阴影的弹出列表（选中项强调色与对勾）。
pub fn dropdown(ui: &mut Ui, id: &str, idx: &mut usize, options: &[&str], width: f32, height: f32, enabled: bool) -> bool {
    let mut changed = false;
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(width, height),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let open_id = ui.make_persistent_id(("wd_combo_open", id));
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false)) && enabled;
    if resp.clicked() && enabled {
        open = !open;
    }
    let hovered = enabled && resp.hovered();
    let radius = 9.0_f32.min(height * 0.5);
    {
        let p = ui.painter_at(rect);
        let bg = if !enabled {
            theme::blend(theme::INSET, theme::BASE, 0.5)
        } else if open || hovered {
            theme::blend(theme::INSET, theme::RAISED, 0.75)
        } else {
            theme::INSET
        };
        let border = if !enabled {
            theme::LINE_SOFT
        } else if open {
            theme::ACCENT
        } else if hovered {
            theme::MUTED
        } else {
            theme::LINE
        };
        let r = rect.shrink(0.5);
        p.rect_filled(r, radius, bg);
        p.rect_stroke(r, radius, Stroke::new(1.0_f32, border), StrokeKind::Inside);
        let fg = if enabled { theme::TEXT } else { theme::FAINT };
        let f = theme::text_font(12.5);
        let label = options.get(*idx).copied().unwrap_or("");
        let t = ellipsize(&p, label, &f, (width - 34.0).max(10.0));
        p.text(pos2(rect.left() + 9.0, rect.center().y), Align2::LEFT_CENTER, t, f, fg);
        let cx = rect.right() - 14.0;
        let cy = rect.center().y;
        let acol = if open {
            theme::ACCENT
        } else if enabled {
            theme::MUTED
        } else {
            theme::FAINT
        };
        p.add(egui::Shape::line(
            vec![
                pos2(cx - 4.0, cy - 2.0),
                pos2(cx, cy + 2.0),
                pos2(cx + 4.0, cy - 2.0),
            ],
            Stroke::new(1.5_f32, acol),
        ));
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    if open {
        let area_id = egui::Id::new(("wd_combo_area", id));
        let area = egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(rect.left(), rect.bottom() + 3.0))
            .show(ui.ctx(), |ui| {
                let shadow = egui::epaint::Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 0,
                    color: Color32::from_black_alpha(120),
                };
                egui::Frame::new()
                    .fill(theme::RAISED)
                    .stroke(Stroke::new(1.0_f32, theme::LINE))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(5))
                    .shadow(shadow)
                    .show(ui, |ui| {
                        ui.set_min_width((width - 8.0).max(80.0));
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
                        let item_w = ui.available_width().max(width - 16.0);
                        for (i, opt) in options.iter().enumerate() {
                            let (ir, ir_resp) = ui.allocate_exact_size(Vec2::new(item_w, 26.0), Sense::click());
                            let selected = *idx == i;
                            let ip = ui.painter_at(ir);
                            if selected {
                                ip.rect_filled(ir, 7.0, theme::blend(theme::RAISED, theme::ACCENT, 0.20));
                            } else if ir_resp.hovered() {
                                ip.rect_filled(ir, 7.0, theme::blend(theme::RAISED, theme::TEXT, 0.06));
                            }
                            let fore = if selected { theme::ACCENT } else { theme::TEXT };
                            let f = theme::text_font(12.2);
                            let t = ellipsize(&ip, opt, &f, (ir.width() - 34.0).max(10.0));
                            ip.text(pos2(ir.left() + 9.0, ir.center().y), Align2::LEFT_CENTER, t, f, fore);
                            if selected {
                                // 对勾
                                let cx = ir.right() - 14.0;
                                let cy = ir.center().y;
                                ip.add(egui::Shape::line(
                                    vec![pos2(cx - 4.0, cy + 0.5), pos2(cx - 1.0, cy + 3.5), pos2(cx + 4.5, cy - 3.0)],
                                    Stroke::new(1.6_f32, theme::ACCENT),
                                ));
                            }
                            if ir_resp.clicked() {
                                *idx = i;
                                changed = true;
                                open = false;
                            }
                        }
                    });
            });
        let popup_rect = area.response.rect;
        if ui.input(|i| i.pointer.any_click()) {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if !popup_rect.contains(pos) && !rect.contains(pos) {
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
