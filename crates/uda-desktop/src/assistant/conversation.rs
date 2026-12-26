//! Conversation components that share the workspace address and listing conventions.
use super::*;

pub(super) const SURFACE: Color32 = rgb(0x212327);
pub(super) const RULE: Color32 = rgb(0x393d43);
pub(super) const WELL: Color32 = rgb(0x191b1f);

/// A split flow edge, with the same colors as code and data references.
pub(super) fn mark(ui: &mut Ui, size: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = |x: f32, y: f32| r.min + vec2(x, y) * (size / 20.);
    let paint = ui.painter();
    for points in [
        vec![p(4., 4.), p(4., 16.)],
        vec![p(4., 10.), p(10., 10.), p(15., 5.)],
    ] {
        paint.add(Shape::line(points, Stroke::new(1.6_f32, BLUE)));
    }
    for (x, y, color) in [(4., 4., BLUE), (4., 16., BLUE), (15., 5., TEAL)] {
        paint.rect_filled(Rect::from_center_size(p(x, y), vec2(5., 5.)), 1, color);
    }
}

pub(super) fn header_tabs(ui: &mut Ui, a: &mut Assistant, review: bool) {
    let active = if a.map_open {
        2
    } else if a.notes {
        3
    } else {
        usize::from(a.investigate)
    };
    let idle = a.run.is_none();
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
    fill(
        ui,
        rect(bar.left(), bar.bottom() - 1., bar.width(), 1.),
        RULE,
    );
    let mut x = bar.left();
    let mut marker = bar;
    for (i, title) in [
        "Chat",
        "Investigate",
        "Map",
        if review { "Review" } else { "Project" },
    ]
    .iter()
    .enumerate()
    {
        let w = bar.width() * [0.19, 0.33, 0.2, 0.28][i];
        let r = rect(x, bar.top(), w, bar.height() - 2.);
        x += w;
        let id = ui.id().with(("chat-tab", i));
        let resp = ui.interact(r, id, if idle { Sense::click() } else { Sense::hover() });
        let hot = resp.hovered() && idle;
        let hover = ui.ctx().animate_bool_with_time(id, hot, 0.105);
        if hot {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand)
        }
        if hover > 0. {
            ui.painter()
                .rect_filled(r, 4, Color32::from_white_alpha((13. * hover) as u8));
        }
        let color = if i == active && !a.settings {
            marker = r;
            BLUE
        } else if i == 3 && review {
            TEAL
        } else if hot {
            TEXT
        } else {
            DIM
        };
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            *title,
            FontId::proportional(13.5),
            color,
        );
        if idle && resp.clicked() {
            a.map_open = i == 2;
            a.notes = i == 3;
            a.settings = false;
            if i < 2 {
                a.investigate = i == 1;
            }
        }
    }
    if !a.settings {
        let left = ui.ctx().animate_value_with_time(
            ui.id().with("tab-x"),
            marker.left() - bar.left(),
            0.14,
        );
        let width = ui
            .ctx()
            .animate_value_with_time(ui.id().with("tab-w"), marker.width(), 0.14);
        fill(
            ui,
            rect(bar.left() + left, bar.bottom() - 2., width, 2.),
            BLUE,
        );
    }
}
pub(super) fn location(ui: &mut Ui, d: &Document) {
    let address = d.position.address;
    let name = d.describe(address);
    let glyph = match d.position.view {
        View::Pseudocode => ic::FUNCTION,
        View::Assembly => ic::CODE_SIMPLE,
        View::Hex => ic::BINARY,
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).size(16.).color(BLUE));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(hex(address))
                    .monospace()
                    .size(12.)
                    .color(TEAL),
            );
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let text = if name == hex(address) {
                    format!("{:?}", d.position.view)
                } else {
                    name
                };
                ui.add(Label::new(RichText::new(&text).size(13.).color(TEXT)).truncate())
                    .on_hover_text(text);
            });
        });
    });
}
pub(super) fn references(ui: &mut Ui, d: &mut Document, l: &mut workspace::LayoutState) {
    let here = d.position.address;
    let entry = d
        .analysis
        .function_at(here)
        .map_or(here, |i| d.analysis.functions[i].address);
    let count = d.analysis.incoming(entry).len();
    let mut jump = None;
    Frame::new()
        .fill(rgb(0x272b31))
        .stroke((1., RULE))
        .corner_radius(6)
        .inner_margin(11)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            location(ui, d);
            let noun = if count == 1 {
                "reference"
            } else {
                "references"
            };
            let suffix = if !d.analysis.finished {
                "   ·   Indexing…"
            } else {
                ""
            };
            ui.label(
                RichText::new(if entry == here {
                    format!("{count} incoming {noun}{suffix}")
                } else {
                    format!("{count} incoming {noun} to {}{suffix}", hex(entry))
                })
                .size(12.)
                .color(DIM),
            );
            for link in d.analysis.incoming(entry).iter().take(3) {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(ic::ARROW_BEND_DOWN_RIGHT)
                            .color(FAINT)
                            .size(15.),
                    );
                    let name = d.describe(link.function);
                    let label = RichText::new(&name).size(13.).color(BLUE);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(hex(link.from))
                                .size(12.)
                                .monospace()
                                .color(DIM),
                        );
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            if ui
                                .add(Label::new(label).truncate().sense(Sense::click()))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}  ·  {} at {}",
                                    name,
                                    link.kind,
                                    hex(link.from)
                                ))
                                .clicked()
                            {
                                jump = Some(link.from)
                            }
                        });
                    });
                });
            }
        });
    if let Some(address) = jump
        && let Err(e) = d.navigate(Position {
            address,
            view: View::Assembly,
        })
    {
        l.log.push(e);
    }
}

pub(super) fn question(ui: &mut Ui, msg: &Line, d: &mut Document, l: &mut workspace::LayoutState) {
    let inner = Frame::new()
        .fill(rgb(0x292f38))
        .inner_margin(Margin::symmetric(12, 10))
        .corner_radius(4)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("You").size(13.).color(BLUE).strong());
                if let Some(pos) = msg.origin {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label =
                            RichText::new(format!("{}  {}", hex(pos.address), ic::ARROW_UP_RIGHT))
                                .size(12.)
                                .color(DIM);
                        if ui
                            .link(label)
                            .on_hover_text(format!(
                                "Return to {} in {:?}",
                                d.describe(pos.address),
                                pos.view
                            ))
                            .clicked()
                            && let Err(e) = d.navigate(pos)
                        {
                            l.log.push(e);
                        }
                    });
                }
            });
            ui.add(
                Label::new(RichText::new(&msg.text).size(14.5).color(TEXT))
                    .wrap()
                    .selectable(true),
            );
        });
    let r = inner.response.rect;
    fill(ui, rect(r.left(), r.top() + 3., 2., r.height() - 6.), BLUE);
}

pub(super) fn actions(ui: &mut Ui, id: Id, entries: &[Line]) {
    let tool = |e: &Line| {
        let mut name = e
            .text
            .split_whitespace()
            .next()
            .unwrap_or("")
            .replace('_', " ");
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        name
    };
    let count = entries.len();
    let title = match entries {
        [] => return,
        [one] => tool(one),
        [a, b] => format!("{}   →   {}", tool(a), tool(b)),
        _ => format!("{count} actions   ·   {}", tool(&entries[count - 1])),
    };
    let mut state = collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        state.toggle(ui)
    }
    let amount = state.openness(ui.ctx());
    let center = r.left_center() + vec2(9., 0.);
    let rot = emath::Rot2::from_angle(amount * std::f32::consts::FRAC_PI_2);
    let points = [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)].map(|v| center + rot * v);
    ui.painter().add(Shape::line(points.to_vec(), (1.5, FAINT)));
    ui.painter()
        .with_clip_rect(r.intersect(ui.clip_rect()))
        .text(
            r.left_center() + vec2(24., 0.),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(12.5),
            DIM,
        );
    state.show_body_unindented(ui, |ui| {
        for entry in entries {
            let (name, args) = entry.text.split_once("  ").unwrap_or((&entry.text, ""));
            let row = Frame::new()
                .inner_margin(Margin {
                    left: 24,
                    right: 0,
                    top: 2,
                    bottom: 2,
                })
                .show(ui, |ui| {
                    ui.label(RichText::new(name).size(13.).color(TEAL));
                    ui.add(
                        Label::new(RichText::new(args).monospace().size(12.).color(DIM))
                            .wrap()
                            .selectable(true),
                    );
                });
            let r = row.response.rect;
            fill(
                ui,
                rect(r.left() + 8., r.top() - 3., 1., r.height() + 6.),
                LINE,
            );
            ui.painter().circle_filled(r.min + vec2(8.5, 10.), 3., BLUE);
        }
    });
}
