//! 纯绘制与交互：HUD 单行条与展开面板。只收集 Action，不直接改应用状态。

use std::sync::Arc;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Id, Pos2,
    Rect, Sense, Shape, Stroke, StrokeKind, Vec2,
};
use eframe::egui::epaint::{Mesh, RectShape};

use super::view::{CardView, ViewData};

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Refresh,
    ResetClick,
    ToggleCompact,
    Close,
    TogglePin,
    ToggleMute,
    VersionClick,
    Hide,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionKind {
    Normal,
    Update,
}

pub struct DrawCtx<'a> {
    pub data: &'a ViewData,
    pub compact: bool,
    pub pinned: bool,
    pub muted: bool,
    pub reset_armed: bool,
    pub reset_in_flight: bool,
    pub reset_failed: Option<&'a str>,
    pub version_text: &'a str,
    pub version_kind: VersionKind,
    pub version_tooltip: &'a str,
    pub time: f64,
}

pub fn draw(ui: &mut egui::Ui, d: &DrawCtx<'_>, actions: &mut Vec<Action>) -> Vec2 {
    if d.compact {
        hud(ui, d, actions)
    } else {
        expanded(ui, d, actions)
    }
}

// ── 基础工具 ──────────────────────────────────────────────

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from("bold")))
}

fn reg(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn white(a: f32) -> Color32 {
    rgba(255, 255, 255, a)
}

fn with_a(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn accent(hex: u32) -> Color32 {
    rgb(((hex >> 16) & 0xff) as u8, ((hex >> 8) & 0xff) as u8, (hex & 0xff) as u8)
}

/// 预乘 RGBA 空间的线性插值（等价于 CSS 颜色混合）。
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let pa = a.to_array();
    let pb = b.to_array();
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_premultiplied(
        f(pa[0], pb[0]),
        f(pa[1], pb[1]),
        f(pa[2], pb[2]),
        f(pa[3], pb[3]),
    )
}

/// 圆角矩形网格（扇形三角化），每个顶点按闭包取色，可做渐变/圆锥渐变。
fn rounded_rect_mesh(
    rect: Rect,
    radius: f32,
    color_at: impl Fn(Pos2) -> Color32,
    seg: usize,
) -> Mesh {
    let r = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    let mut pts: Vec<Pos2> = Vec::new();
    let seg = seg.max(1);
    let corners = [
        (pos2(rect.left() + r, rect.top() + r), 180.0f32),
        (pos2(rect.right() - r, rect.top() + r), 270.0),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), 90.0),
    ];
    for (c, start) in corners {
        for i in 0..=seg {
            let a = (start + 90.0 * i as f32 / seg as f32).to_radians();
            pts.push(pos2(c.x + r * a.cos(), c.y + r * a.sin()));
        }
    }
    let mut mesh = Mesh::default();
    let c = rect.center();
    mesh.colored_vertex(c, color_at(c));
    for &pt in &pts {
        mesh.colored_vertex(pt, color_at(pt));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    mesh
}

/// 带上下渐变的文字：分层裁剪并覆盖文字颜色。
fn gradient_text(
    p: &egui::Painter,
    pos: Pos2,
    anchor: Align2,
    text: &str,
    font: FontId,
    top: Color32,
    bottom: Color32,
    bands: usize,
) {
    if text.is_empty() {
        return;
    }
    let g = p.layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER);
    let rect = anchor.anchor_rect(Rect::from_min_size(pos, g.size()));
    let bands = bands.max(1);
    let h = rect.height();
    for i in 0..bands {
        let t = if bands <= 1 {
            0.0
        } else {
            i as f32 / (bands - 1) as f32
        };
        let c = mix(top, bottom, t);
        let y0 = rect.top() + h * (i as f32 / bands as f32);
        let y1 = if i + 1 == bands {
            rect.bottom() + 1.0
        } else {
            rect.top() + h * ((i + 1) as f32 / bands as f32)
        };
        let clip = Rect::from_min_max(
            pos2(rect.left() - 2.0, y0),
            pos2(rect.right() + 2.0, y1),
        );
        p.with_clip_rect(clip)
            .galley_with_override_text_color(rect.min, g.clone(), c);
    }
}

/// 超宽文本截断并加省略号（按字符二分）。
fn ellipsize(
    p: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> Arc<egui::Galley> {
    let g = p.layout_no_wrap(text.to_string(), font.clone(), color);
    if g.size().x <= max_w {
        return g;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut s: String = chars[..mid].iter().collect();
        s.push('…');
        let w = p.layout_no_wrap(s, font.clone(), color).size().x;
        if w <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut s: String = chars[..lo].iter().collect();
    s.push('…');
    p.layout_no_wrap(s, font, color)
}

fn text_w(p: &egui::Painter, text: &str, font: FontId) -> f32 {
    p.layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER)
        .size()
        .x
}

// ── 矢量图标（全部手绘，避免字体缺字）──────────────────────

fn icon_close(p: &egui::Painter, c: Pos2, half: f32, color: Color32, w: f32) {
    p.line_segment(
        [pos2(c.x - half, c.y - half), pos2(c.x + half, c.y + half)],
        Stroke::new(w, color),
    );
    p.line_segment(
        [pos2(c.x + half, c.y - half), pos2(c.x - half, c.y + half)],
        Stroke::new(w, color),
    );
}

fn icon_check(p: &egui::Painter, c: Pos2, k: f32, color: Color32) {
    p.line(
        vec![
            pos2(c.x - 4.2 * k, c.y + 0.4 * k),
            pos2(c.x - 1.2 * k, c.y + 3.4 * k),
            pos2(c.x + 4.4 * k, c.y - 3.4 * k),
        ],
        Stroke::new(1.7 * k, color),
    );
}

fn icon_fold(p: &egui::Painter, c: Pos2, k: f32, color: Color32) {
    // 向下的尖角 + 底部横线
    p.line(
        vec![
            pos2(c.x - 3.4 * k, c.y - 3.4 * k),
            pos2(c.x, c.y),
            pos2(c.x + 3.4 * k, c.y - 3.4 * k),
        ],
        Stroke::new(1.6 * k, color),
    );
    p.line_segment(
        [pos2(c.x - 5.0 * k, c.y + 4.0 * k), pos2(c.x + 5.0 * k, c.y + 4.0 * k)],
        Stroke::new(1.8 * k, color),
    );
}

fn icon_expand(p: &egui::Painter, c: Pos2, k: f32, color: Color32) {
    // icon_fold 的上下镜像：向上的尖角 + 顶部横线
    p.line(
        vec![
            pos2(c.x - 3.4 * k, c.y + 3.4 * k),
            pos2(c.x, c.y),
            pos2(c.x + 3.4 * k, c.y + 3.4 * k),
        ],
        Stroke::new(1.6 * k, color),
    );
    p.line_segment(
        [pos2(c.x - 5.0 * k, c.y - 4.0 * k), pos2(c.x + 5.0 * k, c.y - 4.0 * k)],
        Stroke::new(1.8 * k, color),
    );
}

fn icon_pin(p: &egui::Painter, c: Pos2, k: f32, color: Color32) {
    p.circle_filled(pos2(c.x, c.y - 3.6 * k), 3.1 * k, color);
    p.add(Shape::convex_polygon(
        vec![
            pos2(c.x - 3.8 * k, c.y - 1.4 * k),
            pos2(c.x + 3.8 * k, c.y - 1.4 * k),
            pos2(c.x, c.y + 2.6 * k),
        ],
        color,
        Stroke::NONE,
    ));
    p.line_segment(
        [pos2(c.x, c.y + 2.0 * k), pos2(c.x, c.y + 6.4 * k)],
        Stroke::new(1.5 * k, color),
    );
}

fn icon_speaker(p: &egui::Painter, c: Pos2, k: f32, color: Color32, muted: bool) {
    let body = Rect::from_min_max(
        pos2(c.x - 6.0 * k, c.y - 2.0 * k),
        pos2(c.x - 3.2 * k, c.y + 2.0 * k),
    );
    p.rect_filled(body, CornerRadius::same(1), color);
    p.add(Shape::convex_polygon(
        vec![
            pos2(c.x - 3.2 * k, c.y - 2.0 * k),
            pos2(c.x + 1.2 * k, c.y - 5.2 * k),
            pos2(c.x + 1.2 * k, c.y + 5.2 * k),
            pos2(c.x - 3.2 * k, c.y + 2.0 * k),
        ],
        color,
        Stroke::NONE,
    ));
    if muted {
        p.line_segment(
            [pos2(c.x + 3.0 * k, c.y - 3.0 * k), pos2(c.x + 6.2 * k, c.y + 3.0 * k)],
            Stroke::new(1.5 * k, color),
        );
        p.line_segment(
            [pos2(c.x + 6.2 * k, c.y - 3.0 * k), pos2(c.x + 3.0 * k, c.y + 3.0 * k)],
            Stroke::new(1.5 * k, color),
        );
    } else {
        for r in [2.7f32, 4.7] {
            let mut pts = Vec::with_capacity(9);
            for i in 0..=8 {
                let deg = -48.0 + 96.0 * (i as f32 / 8.0);
                let a = deg.to_radians();
                pts.push(pos2(c.x + (1.0 + r * a.cos()) * k, c.y + r * a.sin() * k));
            }
            p.line(pts, Stroke::new(1.3 * k, color));
        }
    }
}

fn icon_rotate(p: &egui::Painter, c: Pos2, k: f32, color: Color32, clockwise: bool) {
    let r = 4.8 * k;
    let n = 26;
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let deg = 30.0 + 300.0 * (i as f32 / n as f32);
        let a = deg.to_radians();
        let x = if clockwise { a.cos() } else { -a.cos() };
        let y = a.sin();
        pts.push(pos2(c.x + r * x, c.y + r * y));
    }
    p.line(pts.clone(), Stroke::new(1.5 * k, color));
    let end = *pts.last().unwrap();
    let a = 330.0f32.to_radians();
    let dir = if clockwise {
        vec2(-a.sin(), a.cos())
    } else {
        vec2(a.sin(), a.cos())
    };
    let len = 3.6 * k;
    let wing = 3.0 * k;
    let perp = vec2(-dir.y, dir.x);
    let base = pos2(end.x - dir.x * len, end.y - dir.y * len);
    p.line_segment(
        [pos2(base.x + perp.x * wing, base.y + perp.y * wing), end],
        Stroke::new(1.5 * k, color),
    );
    p.line_segment(
        [pos2(base.x - perp.x * wing, base.y - perp.y * wing), end],
        Stroke::new(1.5 * k, color),
    );
}

fn icon_spinner(p: &egui::Painter, c: Pos2, k: f32, color: Color32, phase: f32) {
    let r = 4.6 * k;
    let start = phase * 360.0;
    let mut pts = Vec::with_capacity(17);
    for i in 0..=16 {
        let a = (start + 250.0 * (i as f32 / 16.0)).to_radians();
        pts.push(pos2(c.x + r * a.cos(), c.y + r * a.sin()));
    }
    p.line(pts, Stroke::new(1.6 * k, color));
}

fn conic_color(frac: f32) -> Color32 {
    const STOPS: [(f32, [u8; 3]); 4] = [
        (0.0, [0xd9, 0x77, 0x57]),
        (0.33, [0x10, 0xa3, 0x7f]),
        (0.66, [0x9b, 0x8c, 0xff]),
        (1.0, [0xd9, 0x77, 0x57]),
    ];
    let f = frac.rem_euclid(1.0);
    for w in STOPS.windows(2) {
        let (a, ca) = w[0];
        let (b, cb) = w[1];
        if f >= a && f <= b {
            let t = ((f - a) / (b - a)).clamp(0.0, 1.0);
            let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
            return rgb(lerp(ca[0], cb[0]), lerp(ca[1], cb[1]), lerp(ca[2], cb[2]));
        }
    }
    rgb(0xd9, 0x77, 0x57)
}

/// 品牌标记：11×11 圆角方块 + 圆锥渐变 + 柔光。
fn paint_brand_mark(p: &egui::Painter, rect: Rect) {
    p.circle_filled(rect.center(), 11.0, rgba(155, 140, 255, 0.10));
    p.circle_filled(rect.center(), 7.5, rgba(155, 140, 255, 0.14));
    let mesh = rounded_rect_mesh(
        rect,
        3.0,
        |pt| {
            let d = pt - rect.center();
            let ang = d.y.atan2(d.x).to_degrees();
            conic_color((ang + 90.0 - 30.0) / 360.0)
        },
        3,
    );
    p.add(Shape::mesh(mesh));
}

// ── HUD（常亮单行条）──────────────────────────────────────

fn hud(ui: &mut egui::Ui, d: &DrawCtx<'_>, actions: &mut Vec<Action>) -> Vec2 {
    let o = ui.max_rect().min;
    let p = ui.painter().clone();

    let font = bold(12.5);
    let tok_g = p.layout_no_wrap(d.data.grand_tokens.clone(), font.clone(), Color32::PLACEHOLDER);
    let cost_g = p.layout_no_wrap(d.data.grand_cost.clone(), font.clone(), Color32::PLACEHOLDER);
    let w_tok = tok_g.size().x;
    let w_cost = cost_g.size().x;
    let content_w = w_tok + 14.0 + w_cost;
    // 左右留白 47：右侧要容下 hover 时的展开 + 关闭两个按钮，且不与数字相贴
    let w = (47.0 + content_w + 47.0).clamp(96.0, 320.0);
    let h = 26.0;
    let full = Rect::from_min_size(o, vec2(w, h));

    let hovered = ui.rect_contains_pointer(full);
    let t = ui.ctx().animate_bool_with_time(Id::unique("tr_hud_hover"), hovered, 0.15);

    // 背景与描边
    let bg_a = 0.40 + 0.12 * t;
    p.rect_filled(full, CornerRadius::same(13), rgba(8, 10, 14, bg_a));
    p.rect_stroke(
        full,
        CornerRadius::same(13),
        Stroke::new(1.0, white(0.06)),
        StrokeKind::Inside,
    );

    // 整条可拖拽（按钮稍后注册，点击时优先命中按钮）
    let drag_res = ui.interact(full, Id::unique("tr_hud_drag"), Sense::drag());
    if drag_res.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }

    // 数字与分隔点
    let content_x = o.x + ((w - content_w) / 2.0).max(0.0);
    let cy = o.y + 11.5;
    let tok_rect = Align2::LEFT_CENTER.anchor_rect(Rect::from_min_size(pos2(content_x, cy), tok_g.size()));
    p.galley(tok_rect.min, tok_g, rgb(0xf5, 0xf7, 0xfb));
    p.circle_filled(pos2(content_x + w_tok + 7.0, cy), 1.0, white(0.40));
    let cost_x = content_x + w_tok + 14.0;
    let cost_rect = Align2::LEFT_CENTER.anchor_rect(Rect::from_min_size(pos2(cost_x, cy), cost_g.size()));
    p.galley(cost_rect.min, cost_g, rgb(0x3d, 0xdc, 0x97));

    // hover 才浮现的提示与手柄
    if t > 0.01 {
        let hint_font = reg(6.5);
        let hint_c = with_a(rgb(0x9a, 0xa1, 0xb2), 0.92 * t);
        p.text(
            pos2(tok_rect.center().x, o.y + 18.4),
            Align2::CENTER_TOP,
            "tokens",
            hint_font.clone(),
            hint_c,
        );
        p.text(
            pos2(cost_rect.center().x, o.y + 18.4),
            Align2::CENTER_TOP,
            "cost",
            hint_font,
            hint_c,
        );
        let hc = white(0.75 * t);
        for dx in [7.0f32, 11.0] {
            for dy in [9.5f32, 13.5, 17.5] {
                p.circle_filled(pos2(o.x + dx, o.y + dy), 1.1, hc);
            }
        }
    }

    // 展开按钮（仅 hover 时可见，位于关闭按钮左侧）
    let eb = Rect::from_min_size(pos2(o.x + w - 43.0, o.y + 4.0), vec2(18.0, 18.0));
    let eb_res = ui.interact(eb, Id::unique("tr_hud_expand"), Sense::click());
    let eb_hover = eb_res.hovered();
    if eb_hover {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        p.rect_filled(eb, CornerRadius::same(5), white(0.16));
    }
    let eb_col = if eb_hover {
        white(1.0)
    } else {
        with_a(rgb(0xdf, 0xe3, 0xec), t)
    };
    icon_expand(&p, eb.center(), 1.0, eb_col);
    if eb_res.clicked() {
        actions.push(Action::ToggleCompact);
    }
    let _ = eb_res.on_hover_text("展开面板");

    // 关闭按钮（仅 hover 时可见）
    let cb = Rect::from_min_size(pos2(o.x + w - 21.0, o.y + 4.0), vec2(18.0, 18.0));
    let cb_res = ui.interact(cb, Id::unique("tr_hud_close"), Sense::click());
    let cb_hover = cb_res.hovered();
    if cb_hover {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        p.rect_filled(cb, CornerRadius::same(5), rgba(233, 84, 84, 0.85));
    }
    let cb_col = if cb_hover {
        white(1.0)
    } else {
        with_a(rgb(0xdf, 0xe3, 0xec), t)
    };
    icon_close(&p, cb.center(), 3.2, cb_col, 1.4);
    if cb_res.clicked() {
        actions.push(Action::Hide);
    }

    vec2(w, h)
}

// ── 展开面板 ──────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Mute,
    Pin,
    Reset,
    Refresh,
    Fold,
    Close,
}

struct CardPlan {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    /// 每个芯片的行号
    chip_rows: Vec<usize>,
    chip_ws: Vec<f32>,
}

const CARD_BASE_H: f32 = 104.0;
const CHIP_H: f32 = 16.0;
const CHIP_ROW_STEP: f32 = 19.0;

fn chip_items(cv: &CardView) -> Vec<(&'static str, &str)> {
    let mut v = vec![("入", cv.chip_in.as_str()), ("出", cv.chip_out.as_str())];
    if let Some(c) = cv.chip_cache.as_deref() {
        v.push(("存", c));
    }
    v
}

fn measure_chips(p: &egui::Painter, cv: &CardView, max_w: f32) -> (Vec<f32>, Vec<usize>) {
    let lf = reg(10.0);
    let vf = bold(10.0);
    let mut ws = Vec::new();
    let mut rows = Vec::new();
    let mut x = 0.0f32;
    let mut row = 0usize;
    for (label, value) in chip_items(cv) {
        let lw = text_w(p, label, lf.clone());
        let vw = text_w(p, value, vf.clone());
        let cw = 8.0 + lw + 3.0 + vw + 8.0;
        if x > 0.0 && x + cw > max_w + 0.01 {
            row += 1;
            x = 0.0;
        }
        ws.push(cw);
        rows.push(row);
        x += cw + 4.0;
    }
    (ws, rows)
}

fn card_height(rows: &[usize]) -> f32 {
    let max_row = rows.iter().copied().max().unwrap_or(0);
    CARD_BASE_H + CHIP_ROW_STEP * max_row as f32
}

fn expanded(ui: &mut egui::Ui, d: &DrawCtx<'_>, actions: &mut Vec<Action>) -> Vec2 {
    const W: f32 = 420.0;
    const PAD: f32 = 14.0;
    const GAP: f32 = 8.0;
    const TITLE_H: f32 = 37.0;
    const CARDS_TOP: f32 = 120.0;
    const STATUS_H: f32 = 30.0;

    let o = ui.max_rect().min;
    let p = ui.painter().clone();
    let col_w = (W - PAD * 2.0 - GAP) / 2.0;

    // 卡片布局（含芯片换行后的动态高度）
    let mut plans: Vec<CardPlan> = Vec::new();
    let mut y = CARDS_TOP;
    let n_cards = d.data.cards.len();
    let mut i = 0usize;
    while i < n_cards {
        let last_odd = i + 1 == n_cards && n_cards % 2 == 1;
        if last_odd {
            let cw = W - PAD * 2.0;
            let (ws, rows) = measure_chips(&p, &d.data.cards[i], cw - 24.0);
            let ch = card_height(&rows);
            plans.push(CardPlan { x: PAD, y, w: cw, h: ch, chip_rows: rows, chip_ws: ws });
            y += ch + GAP;
            i += 1;
        } else {
            let (wa, ra) = measure_chips(&p, &d.data.cards[i], col_w - 24.0);
            let ha = card_height(&ra);
            let b = d.data.cards.get(i + 1);
            let (wb, rb, hb) = match b {
                Some(b) => {
                    let (w, r) = measure_chips(&p, b, col_w - 24.0);
                    let h = card_height(&r);
                    (w, r, h)
                }
                None => (Vec::new(), Vec::new(), 0.0),
            };
            let row_h = ha.max(hb);
            plans.push(CardPlan {
                x: PAD,
                y,
                w: col_w,
                h: ha,
                chip_rows: ra,
                chip_ws: wa,
            });
            if b.is_some() {
                plans.push(CardPlan {
                    x: PAD + col_w + GAP,
                    y,
                    w: col_w,
                    h: hb,
                    chip_rows: rb,
                    chip_ws: wb,
                });
                i += 2;
            } else {
                i += 1;
            }
            y += row_h + GAP;
        }
    }
    let cards_bottom = if plans.is_empty() { CARDS_TOP } else { y - GAP };

    // 空态横幅预排版
    let banner_g = d.data.banner.as_ref().map(|(_, body)| {
        let max_w = W - PAD * 2.0 - 22.0;
        p.layout(body.clone(), reg(10.5), Color32::PLACEHOLDER, max_w)
    });
    let banner_h = banner_g
        .as_ref()
        .map(|g| 8.0 + 14.0 + 2.0 + g.size().y + 8.0)
        .unwrap_or(0.0);

    let content_bottom = if banner_g.is_some() {
        CARDS_TOP + banner_h + 8.0
    } else if plans.is_empty() {
        CARDS_TOP
    } else {
        cards_bottom + 8.0
    };
    let h = content_bottom + STATUS_H;
    let full = Rect::from_min_size(o, vec2(W, h));

    // 整窗圆角底 + 渐变 + 描边
    let top_c = rgba(28, 31, 46, 0.66);
    let bot_c = rgba(11, 12, 18, 0.78);
    let mesh = rounded_rect_mesh(
        full,
        18.0,
        |pt| mix(top_c, bot_c, ((pt.y - o.y) / h.max(1.0)).clamp(0.0, 1.0)),
        6,
    );
    p.add(Shape::mesh(mesh));
    p.rect_stroke(
        full,
        CornerRadius::same(18),
        Stroke::new(1.0, white(0.10)),
        StrokeKind::Inside,
    );
    p.line_segment(
        [pos2(o.x + 18.0, o.y + 1.0), pos2(o.x + W - 18.0, o.y + 1.0)],
        Stroke::new(1.0, white(0.07)),
    );

    // ── 标题栏 ──
    let title_drag = Rect::from_min_size(o, vec2(W, TITLE_H));
    let drag_res = ui.interact(title_drag, Id::unique("tr_title_drag"), Sense::drag());
    if drag_res.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }

    // 品牌标记 + 标题
    let mark_top = o.y + 20.0 - 5.5;
    paint_brand_mark(&p, Rect::from_min_size(pos2(o.x + PAD, mark_top), vec2(11.0, 11.0)));
    p.text(
        pos2(o.x + PAD + 11.0 + 8.0, o.y + 20.0),
        Align2::LEFT_CENTER,
        "Token 记录",
        bold(13.0),
        rgb(0xcf, 0xd3, 0xdf),
    );

    // 窗口按钮
    let btn_y = o.y + 7.0;
    let mut bx = o.x + W - PAD - 6.0 * 26.0 - 5.0 * 4.0;
    let kinds = [
        BtnKind::Mute,
        BtnKind::Pin,
        BtnKind::Reset,
        BtnKind::Refresh,
        BtnKind::Fold,
        BtnKind::Close,
    ];
    for (i, kind) in kinds.into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(bx, btn_y), vec2(26.0, 26.0));
        bx += 30.0;
        let res = ui.interact(rect, Id::unique(("tr_btn", i)), Sense::click());
        let hovered = res.hovered();
        let clicked = res.clicked();

        let mut bg = white(0.05);
        let mut fg = rgb(0xae, 0xb4, 0xc2);
        let mut dim = false;
        match kind {
            BtnKind::Mute => {
                if hovered {
                    bg = white(0.12);
                    fg = white(1.0);
                }
                dim = d.muted;
            }
            BtnKind::Pin => {
                if d.pinned {
                    bg = rgba(155, 140, 255, if hovered { 0.36 } else { 0.28 });
                    fg = white(1.0);
                } else if hovered {
                    bg = white(0.12);
                    fg = white(1.0);
                }
            }
            BtnKind::Reset => {
                if d.reset_armed {
                    bg = rgba(233, 84, 84, if hovered { 0.92 } else { 0.85 });
                    fg = white(1.0);
                } else if hovered {
                    bg = white(0.12);
                    fg = white(1.0);
                }
                dim = d.reset_in_flight;
            }
            BtnKind::Refresh | BtnKind::Fold => {
                if hovered {
                    bg = white(0.12);
                    fg = white(1.0);
                }
            }
            BtnKind::Close => {
                if hovered {
                    bg = rgba(233, 84, 84, 0.85);
                    fg = white(1.0);
                }
            }
        }
        if dim {
            bg = bg.gamma_multiply(0.5);
            fg = fg.gamma_multiply(0.5);
        }
        if hovered && !dim {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        // 待确认时的红光
        if kind == BtnKind::Reset && d.reset_armed {
            p.add(RectShape {
                rect: rect.expand(0.5),
                corner_radius: CornerRadius::same(7),
                fill: rgba(233, 84, 84, 0.55),
                stroke: Stroke::NONE,
                stroke_kind: StrokeKind::Outside,
                round_to_pixels: None,
                blur_width: 5.0,
                brush: None,
                angle: 0.0,
            });
        }
        p.rect_filled(rect, CornerRadius::same(7), bg);
        let c = rect.center();
        match kind {
            BtnKind::Mute => icon_speaker(&p, c, 1.0, fg, d.muted),
            BtnKind::Pin => icon_pin(&p, c, 1.0, fg),
            BtnKind::Reset => {
                if d.reset_in_flight {
                    icon_spinner(&p, c, 1.0, fg, ((d.time * 1.6) % 1.0) as f32);
                } else if d.reset_armed {
                    icon_check(&p, c, 1.0, fg);
                } else {
                    icon_rotate(&p, c, 1.0, fg, false);
                }
            }
            BtnKind::Refresh => icon_rotate(&p, c, 1.0, fg, true),
            BtnKind::Fold => icon_fold(&p, c, 1.0, fg),
            BtnKind::Close => icon_close(&p, c, 3.4, fg, 1.5),
        }

        let tip: String = match kind {
            BtnKind::Mute => {
                if d.muted {
                    "音效已关".into()
                } else {
                    "音效已开".into()
                }
            }
            BtnKind::Pin => {
                if d.pinned {
                    "取消置顶".into()
                } else {
                    "置顶".into()
                }
            }
            BtnKind::Reset => {
                if d.reset_in_flight {
                    "正在清空…".into()
                } else if d.reset_armed {
                    "再点一次确认：清空卡片，从现在开始记录".into()
                } else if let Some(err) = d.reset_failed {
                    format!("上次清空失败：{err}（点击重试）")
                } else {
                    "清空卡片，从现在开始记录".into()
                }
            }
            BtnKind::Refresh => "立即刷新".into(),
            BtnKind::Fold => "折叠为 HUD".into(),
            BtnKind::Close => "隐藏到托盘".into(),
        };
        let _ = res.on_hover_text(tip);

        if clicked {
            actions.push(match kind {
                BtnKind::Mute => Action::ToggleMute,
                BtnKind::Pin => Action::TogglePin,
                BtnKind::Reset => Action::ResetClick,
                BtnKind::Refresh => Action::Refresh,
                BtnKind::Fold => Action::ToggleCompact,
                BtnKind::Close => Action::Close,
            });
        }
    }

    // ── 总览 ──
    let ov_top = o.y + TITLE_H;
    let num_cy = ov_top + 14.5;
    let sub_top = o.y + 68.5;
    let col_l = o.x + 16.0 + 183.5 / 2.0;
    let col_r = o.x + W - 16.0 - 183.5 / 2.0;
    let div_x = o.x + W / 2.0;

    // 中间竖向分隔线（透明 → 白 0.12 → 透明）
    let dy0 = ov_top + 6.0;
    let dy1 = ov_top + 39.0;
    let dsteps = 12;
    for i in 0..dsteps {
        let t0 = i as f32 / dsteps as f32;
        let t1 = (i + 1) as f32 / dsteps as f32;
        let m = (t0 + t1) / 2.0;
        let a = if m < 0.5 { m * 2.0 * 0.12 } else { (1.0 - m) * 2.0 * 0.12 };
        p.line_segment(
            [
                pos2(div_x, dy0 + (dy1 - dy0) * t0),
                pos2(div_x, dy0 + (dy1 - dy0) * t1),
            ],
            Stroke::new(1.0, white(a)),
        );
    }

    gradient_text(
        &p,
        pos2(col_l, num_cy),
        Align2::CENTER_CENTER,
        &d.data.grand_tokens,
        bold(24.0),
        rgb(0xff, 0xff, 0xff),
        rgb(0xb9, 0xc0, 0xd0),
        10,
    );
    gradient_text(
        &p,
        pos2(col_r, num_cy),
        Align2::CENTER_CENTER,
        &d.data.grand_cost,
        bold(24.0),
        rgb(0x6f, 0xf0, 0xc0),
        rgb(0x17, 0xa3, 0x7f),
        10,
    );

    let sub_font = reg(11.0);
    let sub_col = rgb(0x8b, 0x92, 0xa3);
    for (cx, text) in [(col_l, &d.data.sub_tokens), (col_r, &d.data.sub_cost)] {
        let g = ellipsize(&p, text, sub_font.clone(), sub_col, 178.0);
        let r = Align2::CENTER_TOP.anchor_rect(Rect::from_min_size(pos2(cx, sub_top), g.size()));
        p.galley(r.min, g, sub_col);
    }

    // ── 7 日柱 ──
    let spark_top = o.y + 86.0;
    let bars_rect = Rect::from_min_size(pos2(o.x + 42.0, spark_top), vec2(W - 42.0 - 16.0, 26.0));
    p.text(
        pos2(o.x + 16.0, spark_top + 13.0),
        Align2::LEFT_CENTER,
        "7日",
        reg(10.0),
        rgb(0x6d, 0x73, 0x83),
    );
    let nd = d.data.days.len();
    if nd > 0 {
        let max = d.data.days.iter().map(|x| x.total).max().unwrap_or(1).max(1) as f64;
        let gap = 4.0;
        let bw = ((bars_rect.width() - gap * (nd as f32 - 1.0)) / nd as f32).max(2.0);
        let bar_radius = CornerRadius { nw: 2, ne: 2, sw: 1, se: 1 };
        for (i, day) in d.data.days.iter().enumerate() {
            let x = bars_rect.left() + i as f32 * (bw + gap);
            let empty = day.total == 0;
            let bh = if empty {
                2.0
            } else {
                ((day.total as f64 / max).sqrt() * 26.0).max(3.2) as f32
            };
            let rect = Rect::from_min_max(pos2(x, bars_rect.bottom() - bh), pos2(x + bw, bars_rect.bottom()));
            if empty {
                p.rect_filled(rect, bar_radius, white(0.035));
            } else {
                if day.is_today {
                    p.add(RectShape {
                        rect: rect.expand(1.0),
                        corner_radius: bar_radius,
                        fill: rgba(111, 240, 192, 0.30),
                        stroke: Stroke::NONE,
                        stroke_kind: StrokeKind::Outside,
                        round_to_pixels: None,
                        blur_width: 4.0,
                        brush: None,
                        angle: 0.0,
                    });
                }
                p.add(Shape::gradient_rect(
                    rect,
                    egui::Direction::TopDown,
                    [rgba(111, 240, 192, 0.90), rgba(23, 163, 127, 0.35)],
                ));
            }
            let hit = Rect::from_min_size(pos2(x, spark_top), vec2(bw, 26.0));
            let res = ui.interact(hit, Id::unique(("tr_day", i)), Sense::hover());
            let _ = res.on_hover_text(day.tip.clone());
        }
    }

    // ── 空态横幅 或 卡片 ──
    if let (Some((title, _)), Some(g)) = (&d.data.banner, banner_g) {
        let b_rect = Rect::from_min_size(pos2(o.x + PAD, o.y + CARDS_TOP), vec2(W - PAD * 2.0, banner_h));
        p.rect_filled(b_rect, CornerRadius::same(10), rgba(255, 196, 90, 0.08));
        p.rect_stroke(
            b_rect,
            CornerRadius::same(10),
            Stroke::new(1.0, rgba(255, 196, 90, 0.20)),
            StrokeKind::Inside,
        );
        p.text(
            pos2(b_rect.left() + 11.0, b_rect.top() + 8.0),
            Align2::LEFT_TOP,
            title,
            bold(11.0),
            rgb(0xf0, 0xd5, 0x8a),
        );
        p.galley(
            pos2(b_rect.left() + 11.0, b_rect.top() + 8.0 + 14.0 + 2.0),
            g,
            rgb(0xc9, 0xb9, 0x8a),
        );
    } else {
        for (i, (cv, plan)) in d.data.cards.iter().zip(plans.iter()).enumerate() {
            let cr = Rect::from_min_size(pos2(o.x + plan.x, o.y + plan.y), vec2(plan.w, plan.h));
            let res = ui.interact(cr, Id::unique(("tr_card", i)), Sense::hover());
            let hovered = res.hovered();
            let ac = accent(cv.meta.accent);

            // 背景：accent 13% 混合白 0.055 → 白 0.024 → 白 0.012
            let top_c = {
                let af = [ac.r() as f32, ac.g() as f32, ac.b() as f32];
                let alpha = 0.13 + 0.87 * 0.055;
                let ch = |v: f32| ((v * 0.13 + 255.0 * 0.87 * 0.055) / alpha).round().min(255.0) as u8;
                Color32::from_rgba_unmultiplied(ch(af[0]), ch(af[1]), ch(af[2]), (alpha * 255.0).round() as u8)
            };
            let mid_c = white(0.024);
            let bot_c = white(0.012);
            let mesh = rounded_rect_mesh(
                cr,
                14.0,
                |pt| {
                    let t = ((pt.y - cr.top()) / cr.height().max(1.0)).clamp(0.0, 1.0);
                    if t < 0.46 {
                        mix(top_c, mid_c, t / 0.46)
                    } else {
                        mix(mid_c, bot_c, (t - 0.46) / 0.54)
                    }
                },
                6,
            );
            p.add(Shape::mesh(mesh));

            // 边框 + 顶部内高光
            let border_col = if hovered {
                mix(ac, white(0.08), 0.30)
            } else {
                white(0.075)
            };
            p.rect_stroke(
                cr,
                CornerRadius::same(14),
                Stroke::new(1.0, border_col),
                StrokeKind::Inside,
            );
            p.line_segment(
                [pos2(cr.left() + 14.0, cr.top() + 1.0), pos2(cr.right() - 14.0, cr.top() + 1.0)],
                Stroke::new(1.0, white(0.07)),
            );

            // 左侧强调条
            let bar_rect = Rect::from_min_max(
                pos2(cr.left(), cr.top() + 11.0),
                pos2(cr.left() + 3.0, cr.bottom() - 11.0),
            );
            let bar_cr = CornerRadius { nw: 0, ne: 3, sw: 0, se: 3 };
            p.add(RectShape {
                rect: bar_rect.expand(0.5),
                corner_radius: bar_cr,
                fill: with_a(ac, 0.35),
                stroke: Stroke::NONE,
                stroke_kind: StrokeKind::Outside,
                round_to_pixels: None,
                blur_width: 3.0,
                brush: None,
                angle: 0.0,
            });
            p.rect_filled(bar_rect, bar_cr, ac);

            // 头部
            let head_cy = cr.top() + 22.5;
            let dot_c = pos2(cr.left() + 16.5, head_cy);
            p.circle_filled(dot_c, 5.8, with_a(ac, 0.20));
            p.circle_filled(dot_c, 3.5, ac);

            // 今日胶囊
            let pill_font = bold(10.0);
            let pill_text_w = text_w(&p, &cv.today, pill_font.clone());
            let pill_w = (pill_text_w + 12.0).min(plan.w * 0.5).max(20.0);
            let pill_rect = Rect::from_min_size(
                pos2(cr.right() - 11.0 - pill_w, head_cy - 8.5),
                vec2(pill_w, 17.0),
            );
            p.rect(
                pill_rect,
                CornerRadius::same(9),
                with_a(ac, 0.14),
                Stroke::new(1.0, with_a(ac, 0.22)),
                StrokeKind::Inside,
            );
            let pill_col = mix(ac, white(1.0), 0.30);
            {
                let g = ellipsize(&p, &cv.today, pill_font, pill_col, pill_w - 4.0);
                let r = Align2::CENTER_CENTER.anchor_rect(Rect::from_min_size(pill_rect.center(), g.size()));
                p.galley(r.min, g, pill_col);
            }

            let _ = res.on_hover_text(if cv.meta.network {
                "trproxy 网络层采集（proxy_usage.jsonl）".to_string()
            } else {
                cv.model.clone()
            });

            // 名称 + 网络标签 + 模型
            let text_x = cr.left() + 27.0;
            let meta_right = pill_rect.left() - 7.0;
            let meta_w = (meta_right - text_x).max(8.0);
            let name_cy = head_cy - 6.5;
            let name_font = bold(12.0);
            let name_col = rgb(0xe9, 0xec, 0xf3);
            let tag_font = bold(9.0);
            let tag = if cv.meta.network { Some("网络") } else { None };
            let tag_w = tag
                .map(|t| text_w(&p, t, tag_font.clone()) + 12.0)
                .unwrap_or(0.0);
            let tag_gap = if tag.is_some() { 4.0 } else { 0.0 };
            let name_max = (meta_w - tag_w - tag_gap).max(8.0);
            let ng = ellipsize(&p, &cv.meta.name, name_font, name_col, name_max);
            let name_rect = Align2::LEFT_CENTER.anchor_rect(Rect::from_min_size(pos2(text_x, name_cy), ng.size()));
            p.galley(name_rect.min, ng, name_col);
            if let Some(t) = tag {
                let tag_col = mix(ac, rgb(0xee, 0xf1, 0xf7), 0.45);
                let tr = Rect::from_min_size(
                    pos2(name_rect.right() + tag_gap, name_cy - 7.0),
                    vec2(tag_w, 14.0),
                );
                p.rect_filled(tr, CornerRadius::same(7), with_a(ac, 0.18));
                p.rect_stroke(
                    tr,
                    CornerRadius::same(7),
                    Stroke::new(1.0, with_a(ac, 0.34)),
                    StrokeKind::Inside,
                );
                p.text(tr.center(), Align2::CENTER_CENTER, t, tag_font, tag_col);
            }

            let model_font = reg(10.0);
            let model_col = rgb(0x7f, 0x86, 0x99);
            let mg = ellipsize(&p, &cv.model, model_font, model_col, meta_w);
            let model_rect = Align2::LEFT_CENTER.anchor_rect(Rect::from_min_size(
                pos2(text_x, head_cy + 8.0),
                mg.size(),
            ));
            p.galley(model_rect.min, mg, model_col);

            // 主数字
            let main_cy = cr.top() + 53.0;
            let tok_font = bold(23.0);
            let tok_g = p.layout_no_wrap(cv.tokens.clone(), tok_font, Color32::PLACEHOLDER);
            let tok_rect = Align2::LEFT_CENTER.anchor_rect(Rect::from_min_size(pos2(cr.left() + 13.0, main_cy), tok_g.size()));
            // 渐变字（白 → #c3cadb）
            {
                let bands = 8;
                let hh = tok_rect.height();
                for b in 0..bands {
                    let t = if bands <= 1 { 0.0 } else { b as f32 / (bands - 1) as f32 };
                    let c = mix(rgb(0xff, 0xff, 0xff), rgb(0xc3, 0xca, 0xdb), t);
                    let y0 = tok_rect.top() + hh * (b as f32 / bands as f32);
                    let y1 = if b + 1 == bands {
                        tok_rect.bottom() + 1.0
                    } else {
                        tok_rect.top() + hh * ((b + 1) as f32 / bands as f32)
                    };
                    let clip = Rect::from_min_max(pos2(tok_rect.left() - 2.0, y0), pos2(tok_rect.right() + 2.0, y1));
                    p.with_clip_rect(clip).galley_with_override_text_color(tok_rect.min, tok_g.clone(), c);
                }
            }
            p.text(
                pos2(tok_rect.right() + 4.0, main_cy + 4.5),
                Align2::LEFT_CENTER,
                "tok",
                reg(10.0),
                rgb(0x7f, 0x86, 0x98),
            );
            let cost_font = bold(15.0);
            let cg = p.layout_no_wrap(cv.cost.clone(), cost_font, Color32::PLACEHOLDER);
            let cost_rect = Align2::RIGHT_CENTER.anchor_rect(Rect::from_min_size(
                pos2(cr.right() - 11.0, main_cy + 0.5),
                cg.size(),
            ));
            p.galley(cost_rect.min, cg, ac);

            // 占比条
            let bar = Rect::from_min_size(pos2(cr.left() + 13.0, cr.top() + 71.5), vec2(cr.width() - 24.0, 4.0));
            p.rect_filled(bar, CornerRadius::same(2), white(0.065));
            let pct = cv.pct.clamp(0.0, 100.0) / 100.0;
            let fill_w = (bar.width() * pct).max(0.0);
            if fill_w > 0.5 {
                let fr = Rect::from_min_size(bar.min, vec2(fill_w.min(bar.width()), bar.height()));
                p.add(RectShape {
                    rect: fr.expand(0.5),
                    corner_radius: CornerRadius::same(2),
                    fill: with_a(ac, 0.35),
                    stroke: Stroke::NONE,
                    stroke_kind: StrokeKind::Outside,
                    round_to_pixels: None,
                    blur_width: 2.5,
                    brush: None,
                    angle: 0.0,
                });
                p.rect_filled(fr, CornerRadius::same(2), ac);
            }

            // 芯片（入 / 出 / 存），按行排布
            let items = chip_items(cv);
            let lf = reg(10.0);
            let vf = bold(10.0);
            let label_col = rgb(0x8e, 0x95, 0xa6);
            let value_col = rgb(0xdd, 0xe2, 0xee);
            let max_row = plan.chip_rows.iter().copied().max().unwrap_or(0);
            let chips_h = CHIP_H + CHIP_ROW_STEP * max_row as f32;
            let chips_top = cr.bottom() - 8.0 - chips_h;
            let mut row_x = [0.0f32; 8];
            for (ci, (label, value)) in items.iter().enumerate() {
                let row = plan.chip_rows.get(ci).copied().unwrap_or(0).min(7);
                let cw = plan.chip_ws.get(ci).copied().unwrap_or(40.0);
                let cx = cr.left() + 13.0 + row_x[row];
                row_x[row] += cw + 4.0;
                let cy = chips_top + row as f32 * CHIP_ROW_STEP + CHIP_H / 2.0;
                let chip_rect = Rect::from_min_size(pos2(cx, cy - CHIP_H / 2.0), vec2(cw, CHIP_H));
                p.rect_filled(chip_rect, CornerRadius::same(8), white(0.045));
                p.rect_stroke(
                    chip_rect,
                    CornerRadius::same(8),
                    Stroke::new(1.0, white(0.065)),
                    StrokeKind::Inside,
                );
                let lg = p.layout_no_wrap(label.to_string(), lf.clone(), Color32::PLACEHOLDER);
                let lr = Align2::LEFT_CENTER.anchor_rect(Rect::from_min_size(pos2(cx + 8.0, cy), lg.size()));
                p.galley(lr.min, lg.clone(), label_col);
                let vx = lr.right() + 3.0;
                p.text(pos2(vx, cy), Align2::LEFT_CENTER, value, vf.clone(), value_col);
            }
        }
    }

    // ── 状态栏 ──
    let sb_y = o.y + h - STATUS_H;
    let sb_cy = sb_y + 14.0;
    p.line_segment(
        [pos2(o.x, sb_y + 0.5), pos2(o.x + W, sb_y + 0.5)],
        Stroke::new(1.0, white(0.05)),
    );

    // 呼吸绿点
    let breath = 0.5 - 0.5 * (d.time * std::f64::consts::PI).cos() as f32;
    let dot_a = 0.4 + 0.6 * breath;
    let dot_c = rgb(0x2e, 0xcf, 0x87);
    p.circle_filled(pos2(o.x + 17.0, sb_cy), 6.0, with_a(dot_c, 0.18 * dot_a));
    p.circle_filled(pos2(o.x + 17.0, sb_cy), 3.0, with_a(dot_c, dot_a));

    p.text(
        pos2(o.x + 26.0, sb_cy),
        Align2::LEFT_CENTER,
        &d.data.updated,
        reg(10.5),
        rgb(0x6f, 0x76, 0x88),
    );

    // 版本号
    let v_font = reg(10.0);
    let vg = p.layout_no_wrap(d.version_text.to_string(), v_font.clone(), Color32::PLACEHOLDER);
    let has_update = d.version_kind == VersionKind::Update;
    let v_right = o.x + W - PAD - if has_update { 10.0 } else { 0.0 };
    let v_rect = Align2::RIGHT_CENTER.anchor_rect(Rect::from_min_size(pos2(v_right, sb_cy), vg.size()));
    let v_col = if has_update {
        let pulse = 0.5 - 0.5 * (d.time * std::f64::consts::TAU / 1.5).cos() as f32;
        mix(rgb(0xf0, 0xc6, 0x74), rgb(0xf7, 0xe9, 0xa8), pulse)
    } else {
        rgb(0x5c, 0x63, 0x74)
    };
    p.galley(v_rect.min, vg, v_col);
    if has_update {
        let pulse = 0.5 - 0.5 * (d.time * std::f64::consts::TAU / 1.5).cos() as f32;
        let dc = rgb(0xe6, 0xc5, 0x47);
        p.circle_filled(pos2(v_rect.right() + 5.0, sb_cy - 4.5), 3.0, with_a(dc, 1.0 - 0.4 * pulse));
    }
    let vhit_rect = Rect::from_min_max(
        pos2(v_rect.left() - 4.0, sb_cy - 10.0),
        pos2(v_rect.right() + if has_update { 10.0 } else { 4.0 }, sb_cy + 10.0),
    );
    let vres = ui.interact(vhit_rect, Id::unique("tr_version"), Sense::click());
    if vres.hovered() && has_update {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let vclicked = vres.clicked();
    let _ = vres.on_hover_text(d.version_tooltip.to_string());
    if vclicked {
        actions.push(Action::VersionClick);
    }

    vec2(W, h)
}
