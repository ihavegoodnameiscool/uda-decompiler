//! Text selection over virtual rows. Store endpoints in content coordinates
//! so the selection survives scrolling without retaining the rendered rows.
use crate::paint::editing_text;
use eframe::egui::{scroll_area::ScrollSource, *};
use std::ops::Range;

pub const SCROLL: ScrollSource = ScrollSource {
    drag: false,
    ..ScrollSource::ALL
};

// Left edge, monospace size and text for each column, in reading order.
pub type Line = Vec<(f32, f32, String)>;

#[derive(Clone, Default)]
pub struct Selection {
    anchor: (usize, f32),
    end: (usize, f32),
    dragging: bool,
    pub copy: bool,
    pub ask: bool,
    pub draft: Option<String>,
}

impl Selection {
    pub fn rows(&self) -> Option<[usize; 2]> {
        self.active().then(|| {
            [
                self.anchor.0.min(self.end.0).saturating_add(1),
                self.anchor.0.max(self.end.0).saturating_add(1),
            ]
        })
    }
    pub fn active(&self) -> bool {
        self.anchor != self.end
    }

    pub fn begin(&mut self, ui: &Ui, select_all: usize) {
        self.copy = false;
        if editing_text(ui.ctx())
            || ui.memory(|m| m.top_modal_layer().is_some())
            || Popup::is_any_open(ui.ctx())
        {
            self.dragging = false;
            return;
        }
        ui.input_mut(|i| {
            if i.key_pressed(Key::Escape) {
                *self = Self::default();
            }
            if select_all > 0 && i.consume_key(Modifiers::COMMAND, Key::A) {
                self.anchor = (0, 0.);
                self.end = (select_all - 1, f32::INFINITY);
            }
            self.copy =
                i.consume_key(Modifiers::COMMAND, Key::C) || i.events.contains(&Event::Copy);
        });
    }

    pub fn menu(&mut self, ui: &mut Ui) {
        if self.active() && ui.button("Ask assistant about selection").clicked() {
            self.ask = true;
            ui.close();
        }
        if self.active() && ui.button("Copy selection").clicked() {
            self.copy = true;
            ui.close();
        }
    }

    pub fn track(&mut self, ui: &Ui, start: usize, len: usize, height: f32) {
        let clip = ui.clip_rect();
        let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
            return;
        };
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if pressed {
            self.dragging = ui.rect_contains_pointer(clip)
                && ui.memory(|m| m.top_modal_layer().is_none())
                && !Popup::is_any_open(ui.ctx());
        }
        if !self.dragging || len == 0 {
            return;
        }
        let local = pos - ui.max_rect().min;
        let row = (start as isize + (local.y / height).floor() as isize).clamp(0, len as isize - 1);
        let point = (row as usize, local.x.max(0.));
        if pressed {
            self.anchor = point;
            self.end = point;
        } else if self.active() || ui.input(|i| !i.pointer.could_any_button_be_click()) {
            self.end = point;
        }
        self.dragging = ui.input(|i| i.pointer.primary_down());
        if self.dragging && self.active() {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
            let delta = clip.clamp(pos) - pos;
            if delta != Vec2::ZERO {
                ui.scroll_with_delta(delta.clamp(Vec2::splat(-32.), Vec2::splat(32.)));
                ui.ctx().request_repaint();
            }
        }
    }

    pub fn finish(
        &mut self,
        ui: &Ui,
        visible: Range<usize>,
        len: usize,
        height: f32,
        line: impl Fn(usize) -> Line,
    ) {
        let ask = std::mem::take(&mut self.ask);
        let capture = ask || self.copy;
        if !self.active() || len == 0 {
            return;
        }
        let (a, b) = if self.anchor < self.end {
            (self.anchor, self.end)
        } else {
            (self.end, self.anchor)
        };
        let mut rows = a.0..(b.0 + 1).min(len);
        if !capture {
            rows.start = rows.start.max(visible.start);
            rows.end = rows.end.min(visible.end);
        }
        let mut copied = String::new();
        for i in rows {
            if ask && copied.len() >= 6000 {
                break;
            }
            let fields = line(i);
            let left = if i == a.0 { a.1 } else { 0. };
            let right = if i == b.0 { b.1 } else { f32::INFINITY };
            let mut any = false;
            for (x, size, text) in fields {
                if text.is_empty() || right <= x {
                    continue;
                }
                if capture && left <= x && right.is_infinite() && !visible.contains(&i) {
                    if any {
                        copied.push(' ');
                    }
                    copied.push_str(&text);
                    any = true;
                    continue;
                }
                let galley = ui.fonts_mut(|fonts| {
                    fonts.layout_no_wrap(text.clone(), FontId::monospace(size), Color32::WHITE)
                });
                let cursor =
                    |p: f32| galley.cursor_from_pos(vec2((p - x).clamp(0., galley.size().x), 0.));
                let (from, to) = (cursor(left), cursor(right));
                if to.index <= from.index {
                    continue;
                }
                if visible.contains(&i) {
                    let origin = ui.max_rect().min + vec2(x, (i - visible.start) as f32 * height);
                    let start = origin + vec2(galley.pos_from_cursor(from).left(), 0.);
                    let end = origin + vec2(galley.pos_from_cursor(to).left(), height);
                    ui.painter().rect_filled(
                        Rect::from_min_max(start, end),
                        0,
                        Color32::from_rgba_unmultiplied(52, 145, 255, 108),
                    );
                }
                if capture {
                    if any {
                        copied.push(' ');
                    }
                    copied.extend(text.chars().skip(from.index).take(to.index - from.index));
                    any = true;
                }
            }
            if capture && i != b.0 {
                copied.push('\n');
            }
        }
        if ask && !copied.is_empty() {
            copied.truncate(copied.floor_char_boundary(copied.len().min(6000)));
            self.draft = Some(format!(
                "Explain this selection and its context.\n\n{copied}"
            ));
        } else if !copied.is_empty() {
            ui.ctx().copy_text(copied);
        }
    }
}
