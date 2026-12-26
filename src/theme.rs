//! 深色主题（玄武岩底色 + 余烬橙强调色）与通用绘制辅助（对齐原版 NeuTheme）。

use eframe::egui::{self, Align2, Color32, CursorIcon, FontFamily, FontId, Pos2, Rect, Response, RichText, Sense, Stroke, TextStyle, Ui, Vec2};

pub const BASE: Color32 = Color32::from_rgb(11, 14, 19);
pub const INSET: Color32 = Color32::from_rgb(17, 22, 30);
pub const RAISED: Color32 = Color32::from_rgb(25, 33, 44);
pub const LINE: Color32 = Color32::from_rgb(42, 52, 66);
pub const LINE_SOFT: Color32 = Color32::from_rgb(28, 37, 48);
pub const TEXT: Color32 = Color32::from_rgb(241, 244, 248);
pub const MUTED: Color32 = Color32::from_rgb(155, 168, 186);
pub const FAINT: Color32 = Color32::from_rgb(108, 122, 140);
pub const ACCENT: Color32 = Color32::from_rgb(255, 124, 77);
pub const ACCENT_LINE: Color32 = Color32::from_rgba_premultiplied(110, 53, 33, 110);
pub const OK: Color32 = Color32::from_rgb(76, 195, 138);
pub const WARN: Color32 = Color32::from_rgb(242, 193, 78);
pub const ERR: Color32 = Color32::from_rgb(240, 98, 122);
pub const INFO: Color32 = Color32::from_rgb(91, 157, 255);
pub const START_GREEN: Color32 = Color32::from_rgb(72, 172, 112);
pub const START_GREEN_HOVER: Color32 = Color32::from_rgb(88, 192, 130);
pub const STOP_RED: Color32 = Color32::from_rgb(203, 76, 88);
pub const STOP_RED_HOVER: Color32 = Color32::from_rgb(224, 94, 105);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(255, 150, 98);
pub const SIDEBAR: Color32 = Color32::from_rgb(13, 17, 24);
pub const CARD_FILL: Color32 = Color32::from_rgb(19, 25, 34);

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}

pub fn lighten(c: Color32, t: f32) -> Color32 {
    blend(c, Color32::from_rgb(255, 255, 255), t)
}

pub fn darken(c: Color32, t: f32) -> Color32 {
    blend(c, Color32::from_rgb(0, 0, 0), t)
}

/// 选中态背景：Base 与 Accent 15% 混合。
pub fn selected_fill() -> Color32 {
    blend(BASE, ACCENT, 0.15)
}

/// 给颜色附加 alpha（返回非预乘语义的颜色，供绘制 API 使用）。
pub fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// 径向柔光：中心为带透明度的颜色，向外渐隐。
pub fn radial_glow(p: &egui::Painter, center: Pos2, radius: f32, color: Color32, alpha: u8) {
    let segs = 28usize;
    let c0 = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha);
    let c1 = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 0);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, c0);
    for i in 0..segs {
        let a = std::f32::consts::TAU * i as f32 / segs as f32;
        mesh.colored_vertex(Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin()), c1);
    }
    for i in 0..segs {
        let i1 = 1 + i as u32;
        let i2 = 1 + ((i + 1) % segs) as u32;
        mesh.add_triangle(0, i1, i2);
    }
    p.add(egui::Shape::mesh(mesh));
}

/// 主内容区背景：保持原版纯色底（无额外渐变/光晕，低开销）。
pub fn paint_backdrop(p: &egui::Painter, rect: Rect) {
    p.rect_filled(rect, 0.0, BASE);
}

pub fn text_font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for path in [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("cjk".to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "cjk".to_owned());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("cjk".to_owned());
            break;
        }
    }
    // 微软雅黑粗体：用于标题、数值与主按钮
    for path in [r"C:\Windows\Fonts\msyhbd.ttc", r"C:\Windows\Fonts\msyhbd.ttf"] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("boldface".to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            let fam = fonts.families.entry(FontFamily::Name("bold".into())).or_default();
            fam.push("boldface".to_owned());
            fam.push("cjk".to_owned());
            break;
        }
    }
    // Segoe MDL2 Assets：原版侧栏图标字体
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segmdl2.ttf") {
        fonts.font_data.insert("icons".to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Name("icons".into())).or_default().push("icons".to_owned());
    }
    ctx.set_fonts(fonts);
    ctx.set_visuals(visuals());
    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(TextStyle::Body, FontId::proportional(13.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(13.0));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
    style.text_styles.insert(TextStyle::Heading, bold_font(18.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.0));
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.interact_size.y = 26.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_width = 9.0;
    style.spacing.scroll.floating_width = 4.0;
    style.spacing.scroll.floating_allocated_width = 0.0;
    style.spacing.scroll.handle_min_length = 28.0;
    style.spacing.scroll.bar_inner_margin = 3.0;
    style.spacing.scroll.bar_outer_margin = 3.0;
    style.spacing.scroll.foreground_color = false;
    style.spacing.scroll.dormant_background_opacity = 0.0;
    style.spacing.scroll.active_background_opacity = 0.0;
    style.spacing.scroll.interact_background_opacity = 0.08;
    style.spacing.scroll.dormant_handle_opacity = 0.0;
    style.spacing.scroll.active_handle_opacity = 0.55;
    style.spacing.scroll.interact_handle_opacity = 0.95;
    ctx.set_style(style);
}

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BASE;
    v.window_fill = INSET;
    v.extreme_bg_color = RAISED;
    v.faint_bg_color = LINE_SOFT;
    v.code_bg_color = BASE;
    v.override_text_color = Some(TEXT);
    v.widgets.noninteractive.bg_fill = INSET;
    v.widgets.noninteractive.weak_bg_fill = INSET;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, MUTED);
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(6);
    v.widgets.inactive.bg_fill = blend(LINE, MUTED, 0.22);
    v.widgets.inactive.weak_bg_fill = RAISED;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    v.widgets.hovered.bg_fill = blend(MUTED, TEXT, 0.12);
    v.widgets.hovered.weak_bg_fill = lighten(RAISED, 0.06);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    v.widgets.active.bg_fill = ACCENT;
    v.widgets.active.weak_bg_fill = blend(BASE, ACCENT, 0.2);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_LINE);
    v.widgets.active.corner_radius = egui::CornerRadius::same(4);
    v.widgets.open.bg_fill = INSET;
    v.widgets.open.weak_bg_fill = INSET;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, LINE);
    v.widgets.open.corner_radius = egui::CornerRadius::same(6);
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(255, 124, 77, 60);
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.window_stroke = Stroke::new(1.0_f32, LINE);
    v.window_corner_radius = egui::CornerRadius::same(10);
    v.menu_corner_radius = egui::CornerRadius::same(8);
    v.popup_shadow = egui::epaint::Shadow::NONE;
    v.window_shadow = egui::epaint::Shadow::NONE;
    v
}

// ---------------- 按钮（对齐原版 PaintButtonCore） ----------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Normal,
    Primary,
    Ghost,
    Danger,
    Segment,
    SegmentOn,
}

pub fn button(ui: &mut Ui, text: &str, kind: Btn, enabled: bool, width: f32, height: f32) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font.clone(), TEXT));
    let auto_w = (galley.size().x + 30.0).max(58.0);
    let w = if width > 0.0 { width } else { auto_w };
    let h = if height > 0.0 { height } else { 30.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let back = BASE;
    let (mut fill, mut line, mut fore) = match kind {
        Btn::Normal => (RAISED, LINE, TEXT),
        Btn::Primary => (ACCENT, ACCENT, BASE),
        Btn::Ghost => (back, back, MUTED),
        Btn::Danger => (blend(INSET, ERR, 0.14), blend(LINE, ERR, 0.5), ERR),
        Btn::Segment => (back, back, MUTED),
        Btn::SegmentOn => (blend(INSET, ACCENT, 0.16), ACCENT_LINE, lighten(ACCENT, 0.12)),
    };
    let mut draw_fill = !matches!(kind, Btn::Ghost | Btn::Segment);
    let mut draw_line = !matches!(kind, Btn::Ghost | Btn::Segment);
    if pressed {
        match kind {
            Btn::Primary => fill = blend(ACCENT, BASE, 0.18),
            Btn::Ghost => {
                fill = RAISED;
                fore = TEXT;
                draw_fill = true;
            }
            Btn::Segment | Btn::SegmentOn => {
                fill = blend(back, ACCENT, 0.26);
                line = ACCENT_LINE;
                fore = ACCENT;
                draw_fill = true;
                draw_line = true;
            }
            Btn::Danger => {
                fill = blend(back, ERR, 0.3);
                fore = TEXT;
            }
            Btn::Normal => {
                fill = blend(RAISED, BASE, 0.25);
                fore = TEXT;
            }
        }
    } else if hovered {
        match kind {
            Btn::Primary => fill = ACCENT_HOVER,
            Btn::Ghost => {
                fill = RAISED;
                fore = TEXT;
                draw_fill = true;
            }
            Btn::Segment | Btn::SegmentOn => {
                fill = blend(back, ACCENT, if kind == Btn::SegmentOn { 0.22 } else { 0.1 });
                line = if kind == Btn::SegmentOn { ACCENT } else { LINE_SOFT };
                fore = if kind == Btn::SegmentOn { ACCENT } else { TEXT };
                draw_fill = true;
                draw_line = true;
            }
            Btn::Danger => {
                fill = blend(back, ERR, 0.26);
                line = ERR;
                fore = TEXT;
            }
            Btn::Normal => {
                fill = blend(RAISED, TEXT, 0.08);
                line = blend(LINE, MUTED, 0.5);
                fore = TEXT;
            }
        }
    }
    if !enabled {
        if matches!(kind, Btn::Ghost | Btn::Segment) {
            draw_fill = false;
            draw_line = false;
        } else {
            fill = blend(INSET, BASE, 0.25);
            line = LINE_SOFT;
        }
        fore = FAINT;
    }
    let p = ui.painter_at(rect);
    let r = rect.shrink(0.5);
    let radius = (10.0_f32).min(h / 2.0);
    if draw_fill {
        p.rect_filled(r, radius, fill);
    }
    if draw_line {
        p.rect_stroke(r, radius, Stroke::new(1.0_f32, line), egui::StrokeKind::Inside);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, text, font, fore);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// 原版 FlatActionButton：大号圆角实心按钮（概览页底部操作按钮）。
pub fn flat_action(ui: &mut Ui, text: &str, bg: Color32, hover: Color32, enabled: bool, width: f32, height: f32) -> Response {
    let font = bold_font(14.0);
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font.clone(), BASE));
    let auto_w = (galley.size().x + 34.0).max(72.0);
    let w = if width > 0.0 { width } else { auto_w };
    let h = if height > 0.0 { height } else { 44.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let fill = if !enabled {
        INSET
    } else if pressed {
        darken(bg, 0.12)
    } else if hovered {
        hover
    } else {
        bg
    };
    let fore = if enabled { BASE } else { FAINT };
    let p = ui.painter_at(rect);
    p.rect_filled(rect.shrink(0.5), 12.0, fill);
    p.text(rect.center(), Align2::CENTER_CENTER, text, font, fore);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

pub fn action_button(ui: &mut Ui, text: &str, bg: Color32, fg: Color32, enabled: bool, width: f32, height: f32) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font.clone(), TEXT));
    let auto_w = (galley.size().x + 30.0).max(58.0);
    let w = if width > 0.0 { width } else { auto_w };
    let h = if height > 0.0 { height } else { 30.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let fill = if !enabled {
        blend(INSET, BASE, 0.25)
    } else if pressed {
        darken(bg, 0.12)
    } else if hovered {
        lighten(bg, 0.12)
    } else {
        bg
    };
    let fore = if enabled { fg } else { FAINT };
    let p = ui.painter_at(rect);
    p.rect_filled(rect.shrink(0.5), 10.0, fill);
    p.text(rect.center(), Align2::CENTER_CENTER, text, font, fore);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    button(ui, text, Btn::Primary, true, 0.0, 30.0)
}

pub fn green_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    flat_action(ui, text, START_GREEN, START_GREEN_HOVER, enabled, 0.0, 30.0)
}

pub fn red_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    flat_action(ui, text, STOP_RED, STOP_RED_HOVER, enabled, 0.0, 30.0)
}

pub fn danger_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    button(ui, text, Btn::Danger, enabled, 0.0, 30.0)
}

// ---------------- 输入控件 ----------------

pub fn text_input(ui: &mut Ui, value: &mut String, width: f32, hint: &str) -> Response {
    let mut te = egui::TextEdit::singleline(value)
        .desired_width(width)
        .margin(egui::Margin::symmetric(9, 6))
        .font(FontId::proportional(13.0));
    if !hint.is_empty() {
        te = te.hint_text(RichText::new(hint).size(12.0).color(FAINT));
    }
    ui.add(te)
}

pub fn text_area(ui: &mut Ui, value: &mut String, width: f32, rows: usize, hint: &str) -> Response {
    let mut te = egui::TextEdit::multiline(value)
        .desired_width(width)
        .desired_rows(rows)
        .background_color(INSET)
        .margin(egui::Margin::symmetric(10, 8))
        .font(FontId::proportional(13.0));
    if !hint.is_empty() {
        te = te.hint_text(RichText::new(hint).size(12.0).color(FAINT));
    }
    ui.add(te)
}

/// 圆角数值输入框（包裹 DragValue）。
pub fn num_edit(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    egui::Frame::new()
        .fill(RAISED)
        .stroke(Stroke::new(1.0_f32, LINE_SOFT))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(7, 4))
        .show(ui, |ui| {
            ui.set_width((width - 12.0).max(20.0));
            ui.spacing_mut().interact_size.x = (width - 12.0).max(20.0);
            add(ui)
        })
        .inner
}

/// 自绘复选框（对齐原版 PaintCheckCore：14px 圆角方框 + 橙色对勾）。
pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: &str) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font.clone(), TEXT));
    let w = 2.0 + 14.0 + 7.0 + galley.size().x + 2.0;
    let h = 22.0;
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    let p = ui.painter_at(rect);
    let box_rect = Rect::from_min_size(Pos2::new(rect.left() + 2.0, rect.center().y - 7.0), Vec2::new(14.0, 14.0));
    let accent = ACCENT;
    let hovered = resp.hovered();
    let border = if *checked { accent } else if hovered { blend(ACCENT_LINE, ACCENT, 0.5) } else { ACCENT_LINE };
    p.rect(box_rect.shrink(0.6), 4.0, INSET, Stroke::new(1.2_f32, border), egui::StrokeKind::Inside);
    if *checked {
        let pts = vec![
            Pos2::new(box_rect.left() + 3.0, box_rect.top() + 7.0),
            Pos2::new(box_rect.left() + 6.0, box_rect.top() + 10.0),
            Pos2::new(box_rect.left() + 11.0, box_rect.top() + 4.0),
        ];
        p.add(egui::Shape::line(pts, Stroke::new(1.7_f32, accent)));
    }
    p.text(
        Pos2::new(box_rect.right() + 7.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        TEXT,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

// ---------------- 卡片与分组标题 ----------------

/// 绘制卡片底：圆角 radius 的竖向渐变（Blend(Inset,Raised,mix) → Inset）+ 1px Line 边。
pub fn paint_card_grad(p: &egui::Painter, rect: Rect, radius: f32, mix: f32, highlight: bool) {
    p.rect_filled(rect, radius, INSET);
    let top = blend(INSET, RAISED, mix * 0.85);
    let h = rect.height().max(1.0);
    let col = |y: f32| blend(top, INSET, ((y - rect.top()) / h).clamp(0.0, 1.0));
    let y1 = rect.top() + radius.min(h / 2.0);
    let y2 = rect.bottom() - radius.min(h / 2.0);
    let band_l = rect.left() + radius;
    let band_r = rect.right() - radius;
    let mesh_rect = |r: Rect, c0: Color32, c1: Color32| {
        if r.height() <= 0.5 || r.width() <= 0.5 {
            return;
        }
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(r.left_top(), c0);
        mesh.colored_vertex(r.right_top(), c0);
        mesh.colored_vertex(r.right_bottom(), c1);
        mesh.colored_vertex(r.left_bottom(), c1);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        p.add(egui::Shape::mesh(mesh));
    };
    if band_r > band_l {
        mesh_rect(
            Rect::from_min_max(Pos2::new(band_l, rect.top()), Pos2::new(band_r, y1)),
            col(rect.top()),
            col(y1),
        );
        mesh_rect(
            Rect::from_min_max(Pos2::new(band_l, y2), Pos2::new(band_r, rect.bottom())),
            col(y2),
            INSET,
        );
    }
    if y2 > y1 {
        mesh_rect(
            Rect::from_min_max(Pos2::new(rect.left(), y1), Pos2::new(rect.right(), y2)),
            col(y1),
            col(y2),
        );
    }
    p.rect_stroke(rect.shrink(0.5), radius, Stroke::new(1.0_f32, LINE_SOFT), egui::StrokeKind::Inside);
    if highlight && rect.width() > 40.0 {
        p.line_segment(
            [
                Pos2::new(rect.left() + 16.0, rect.top() + 1.5),
                Pos2::new(rect.right() - 16.0, rect.top() + 1.5),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 14)),
        );
    }
}

/// 卡片容器：圆角 14 渐变底 + 内边距。
pub fn card(ui: &mut Ui, margin: egui::Margin, add: impl FnOnce(&mut Ui)) {
    let bg_idx = ui.painter().add(egui::Shape::Noop);
    let resp = egui::Frame::new()
        .corner_radius(egui::CornerRadius::same(16))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    let rect = resp.response.rect;
    let mut shapes: Vec<egui::Shape> = Vec::new();
    let radius = 16.0_f32;
    shapes.push(egui::Shape::rect_filled(rect, radius, CARD_FILL));
    let top = blend(CARD_FILL, RAISED, 0.38);
    let h = rect.height().max(1.0);
    let col = |y: f32| blend(top, CARD_FILL, ((y - rect.top()) / h).clamp(0.0, 1.0));
    let y1 = rect.top() + radius.min(h / 2.0);
    let y2 = rect.bottom() - radius.min(h / 2.0);
    let band_l = rect.left() + radius;
    let band_r = rect.right() - radius;
    let mesh_rect = |r: Rect, c0: Color32, c1: Color32, out: &mut Vec<egui::Shape>| {
        if r.height() <= 0.5 || r.width() <= 0.5 {
            return;
        }
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(r.left_top(), c0);
        mesh.colored_vertex(r.right_top(), c0);
        mesh.colored_vertex(r.right_bottom(), c1);
        mesh.colored_vertex(r.left_bottom(), c1);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        out.push(egui::Shape::mesh(mesh));
    };
    if band_r > band_l {
        mesh_rect(
            Rect::from_min_max(Pos2::new(band_l, rect.top()), Pos2::new(band_r, y1)),
            col(rect.top()),
            col(y1),
            &mut shapes,
        );
        mesh_rect(
            Rect::from_min_max(Pos2::new(band_l, y2), Pos2::new(band_r, rect.bottom())),
            col(y2),
            CARD_FILL,
            &mut shapes,
        );
    }
    if y2 > y1 {
        mesh_rect(
            Rect::from_min_max(Pos2::new(rect.left(), y1), Pos2::new(rect.right(), y2)),
            col(y1),
            col(y2),
            &mut shapes,
        );
    }
    shapes.push(egui::Shape::rect_stroke(
        rect.shrink(0.5),
        radius,
        Stroke::new(1.0_f32, LINE_SOFT),
        egui::StrokeKind::Inside,
    ));
    if rect.width() > 40.0 {
        shapes.push(egui::Shape::line_segment(
            [
                Pos2::new(rect.left() + 18.0, rect.top() + 1.5),
                Pos2::new(rect.right() - 18.0, rect.top() + 1.5),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 14)),
        ));
    }
    ui.painter().set(bg_idx, egui::Shape::Vec(shapes));
}

/// 卡片标题（原版 FlatGroupBox：橙色圆点 + 白色粗体标题）。
pub fn group_title(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    let p = ui.painter_at(rect);
    let bar = Rect::from_min_size(Pos2::new(rect.left() + 1.0, rect.top() + 5.0), Vec2::new(3.5, 12.0));
    p.rect_filled(bar, 1.75, ACCENT);
    p.text(
        Pos2::new(rect.left() + 12.0, rect.top() + 11.0),
        Align2::LEFT_CENTER,
        text,
        bold_font(13.5),
        TEXT,
    );
}

/// 卡片标题（无圆点，纯粗体，用于普通 Panel 卡片）。
pub fn card_title(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.text(
        Pos2::new(rect.left(), rect.top() + 12.0),
        Align2::LEFT_CENTER,
        text,
        bold_font(13.5),
        TEXT,
    );
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(bold_font(19.0)).color(TEXT));
}

pub fn sub_heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(MUTED));
}

pub fn section_title(ui: &mut Ui, text: &str) {
    group_title(ui, text);
}

pub fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(FAINT));
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD_FILL)
        .stroke(Stroke::new(1.0_f32, LINE_SOFT))
        .corner_radius(egui::CornerRadius::same(16))
        .inner_margin(egui::Margin::symmetric(16, 12))
}

// ---------------- 迷你折线图 ----------------

pub fn paint_sparkline(p: &egui::Painter, rect: Rect, history: &[f64], color: Color32) {
    if history.len() < 2 {
        return;
    }
    let max_v = history.iter().cloned().fold(0.0f64, f64::max).max(1e-9);
    let n = history.len();
    let pts: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + rect.width() * i as f32 / (n - 1) as f32;
            let ratio = (v / max_v).clamp(0.0, 1.0) as f32;
            let y = rect.bottom() - (rect.height() - 1.0) * ratio;
            Pos2::new(x, y)
        })
        .collect();
    let mut poly = pts.clone();
    poly.push(Pos2::new(pts[n - 1].x, rect.bottom()));
    poly.push(Pos2::new(pts[0].x, rect.bottom()));
    p.add(egui::Shape::convex_polygon(
        poly,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 38),
        Stroke::NONE,
    ));
    p.add(egui::Shape::line(pts, Stroke::new(1.6_f32, color)));
}

pub fn sparkline(ui: &mut Ui, history: &[f64], color: Color32, height: f32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    if history.len() < 2 {
        return;
    }
    paint_sparkline(&ui.painter_at(rect), rect, history, color);
}

pub fn status_color(s: crate::util::CheckStatus) -> Color32 {
    use crate::util::CheckStatus::*;
    match s {
        Pass => OK,
        Warn => WARN,
        Fail => ERR,
        Info => FAINT,
    }
}

pub fn status_tag(s: crate::util::CheckStatus) -> &'static str {
    use crate::util::CheckStatus::*;
    match s {
        Pass => "通过",
        Warn => "警告",
        Fail => "失败",
        Info => "信息",
    }
}
