use eframe::egui::*;
use egui_phosphor::regular as ic;
pub const fn rgb(n: u32) -> Color32 {
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
pub const BG: Color32 = rgb(0x202123);
pub const SIDE: Color32 = rgb(0x242527);
pub const BAR: Color32 = rgb(0x333437);
pub const TAB: Color32 = rgb(0x2c2d30);
pub const LINE: Color32 = rgb(0x46474a);
pub const EDGE: Color32 = rgb(0x121315);
pub const TEXT: Color32 = rgb(0xe7e8ea);
pub const DIM: Color32 = rgb(0xb8bbc2);
pub const FAINT: Color32 = rgb(0x989da6);
pub const BLUE: Color32 = rgb(0x75b9ff);
pub const ACTIVE: Color32 = rgb(0x205d9f);
pub const SEL: Color32 = rgb(0x294461);
pub const TEAL: Color32 = rgb(0x79d5d0);
pub const GOLD: Color32 = rgb(0xf4cb73);
pub const NUMBER: Color32 = rgb(0xf19e7c);
pub const MOD: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    #[cfg(target_os = "macos")]
    for (key, path, family) in [
        (
            "system",
            "/System/Library/Fonts/SFNS.ttf",
            FontFamily::Proportional,
        ),
        (
            "code",
            "/System/Library/Fonts/Menlo.ttc",
            FontFamily::Monospace,
        ),
    ] {
        if let Ok(data) = std::fs::read(path) {
            fonts
                .font_data
                .insert(key.into(), FontData::from_owned(data).into());
            fonts
                .families
                .get_mut(&family)
                .unwrap()
                .insert(0, key.into());
        }
    }
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
    let mut v = Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.widgets.noninteractive.bg_stroke.color = EDGE;
    v.widgets.noninteractive.fg_stroke.color = DIM;
    v.selection.bg_fill = ACTIVE;
    v.selection.stroke.color = BLUE;
    v.popup_shadow.color = Color32::from_black_alpha(75);
    v.panel_fill = SIDE;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.scroll = style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 9.;
        s.spacing.scroll.bar_inner_margin = 1.;
        s.spacing.scroll.bar_outer_margin = 1.;
        s.interaction.tooltip_delay = 0.38;
    });
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn fill(ui: &Ui, r: Rect, c: Color32) {
    ui.painter().rect_filled(r, 0, c);
}
pub fn line(ui: &Ui, x: f32, y: f32, w: f32, h: f32) {
    fill(ui, rect(x, y, w, h), LINE);
}
pub fn label(ui: &Ui, x: f32, y: f32, t: &str, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        t,
        FontId::proportional(size),
        c,
    );
}
pub fn mono(ui: &Ui, x: f32, y: f32, t: &str, size: f32, c: Color32) -> f32 {
    ui.painter()
        .text(
            pos2(x, y),
            Align2::LEFT_CENTER,
            t,
            FontId::monospace(size),
            c,
        )
        .right()
}
pub fn fit(ui: &Ui, x: f32, y: f32, w: f32, t: &str, size: f32, c: Color32) {
    if w < 4. {
        return;
    }
    let mut job = text::LayoutJob::simple_singleline(t.into(), FontId::proportional(size), c);
    job.wrap = text::TextWrapping::truncate_at_width(w);
    let galley = ui.painter().layout_job(job);
    ui.painter()
        .galley(pos2(x, y - galley.size().y / 2.), galley, c);
}
pub fn tool(ui: &Ui, r: Rect, t: &str, color: Color32, tip: &str) -> bool {
    let resp = ui.interact(r, ui.id().with(tip), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            r,
            3,
            if resp.is_pointer_button_down_on() {
                ACTIVE
            } else {
                LINE
            },
        );
    }
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        t,
        FontId::proportional(if t.chars().count() == 1 { 18. } else { 13. }),
        color,
    );
    resp.on_hover_text(tip).clicked()
}
pub fn tab(ui: &Ui, r: Rect, t: &str, selected: bool) -> bool {
    let resp = ui.interact(r, ui.id().with(t), Sense::click());
    fill(
        ui,
        r,
        if selected {
            BG
        } else if resp.hovered() {
            LINE
        } else {
            BAR
        },
    );
    if selected {
        fill(ui, rect(r.left(), r.top(), r.width(), 2.), BLUE);
    }
    fill(ui, rect(r.right() - 1., r.top(), 1., r.height()), EDGE);
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        t,
        FontId::proportional(13.),
        if selected { TEXT } else { DIM },
    );
    resp.clicked()
}
pub fn editing_text(ctx: &Context) -> bool {
    if let Some(id) = ctx.data(|d| d.get_temp::<Id>(Id::new("binding_edit")))
        && ctx.memory(|m| m.has_focus(id))
    {
        return true;
    }
    ctx.memory(|m| {
        [
            "jump", "filter", "api_key", "notebook", "behavior", "model", "prompt",
        ]
        .iter()
        .any(|id| m.has_focus(Id::new(("text_field", id))))
    })
}
pub fn field(ui: &mut Ui, r: Rect, id: &str, s: &mut String, hint: &str, focus: bool) -> Response {
    ui.painter().rect_filled(r, 4, BG);
    label(
        ui,
        r.left() + 7.,
        r.center().y,
        if id == "filter" {
            ic::MAGNIFYING_GLASS
        } else {
            ic::ARROW_BEND_DOWN_RIGHT
        },
        15.,
        DIM,
    );
    let resp = ui.place(
        rect(
            r.left() + 27.,
            r.top() + 3.,
            r.width() - 32.,
            r.height() - 6.,
        ),
        TextEdit::singleline(s)
            .id(Id::new(("text_field", id)))
            .frame(false)
            .hint_text(hint)
            .font(FontId::proportional(13.))
            .desired_width(f32::INFINITY),
    );
    if focus {
        resp.request_focus();
    }
    if s.is_empty() && !resp.has_focus() {
        let key = if id == "filter" { "F" } else { "G" };
        ui.painter().text(
            pos2(r.right() - 8., r.center().y),
            Align2::RIGHT_CENTER,
            format!("{MOD}{key}"),
            FontId::proportional(12.),
            FAINT,
        );
    }
    ui.painter().rect_stroke(
        r,
        4,
        Stroke::new(1_f32, if resp.has_focus() { BLUE } else { LINE }),
        StrokeKind::Inside,
    );
    resp
}
pub fn child(ui: &mut Ui, r: Rect, id: &str) -> Ui {
    let mut sub = ui.new_child(
        UiBuilder::new()
            .id(Id::new(("text_field", id)))
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    sub.set_clip_rect(r.intersect(ui.clip_rect()));
    sub.spacing_mut().item_spacing = Vec2::ZERO;
    sub
}
