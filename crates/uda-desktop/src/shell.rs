use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize, PartialEq, Clone, Debug)]
#[serde(default)]
pub struct Prefs {
    pub nav_right: bool,
    pub dock_top: bool,
    pub nav_float: bool,
    pub dock_float: bool,
    pub nav_width: f32,
    pub dock_height: f32,
    pub nav_rect: Option<[f32; 4]>,
    pub dock_rect: Option<[f32; 4]>,
    pub hidden: [bool; 3],
    bindings: BTreeMap<String, String>,
}
impl Prefs {
    fn path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        Some(PathBuf::from(home).join(".uda/workspace.json"))
    }
    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    pub fn save(&mut self, l: &workspace::LayoutState) -> std::io::Result<()> {
        self.hidden = [l.hide_nav, l.hide_dock, l.hide_bytes];
        if let Some(p) = Self::path() {
            std::fs::create_dir_all(p.parent().unwrap())?;
            let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
            std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(tmp, p)?;
        }
        Ok(())
    }
}
pub fn tabs(ui: &mut Ui, d: &mut Document, r: Rect) {
    fill(ui, rect(r.left(), r.top(), r.width(), 28.), SIDE);
    let mut strip = child(
        ui,
        rect(r.left(), r.top(), r.width() - 35., 28.),
        "locations",
    );
    let mut close = None;
    let mut activate = None;
    ScrollArea::horizontal()
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut strip, |ui| {
            ui.horizontal(|ui| {
                let width = ((r.width() - 36.) / d.tabs.len() as f32).clamp(146., 212.);
                for i in 0..d.tabs.len() {
                    let p = d.tab_position(i);
                    let name = d.describe(p.address);
                    let (row, resp) = ui.allocate_exact_size(vec2(width, 28.), Sense::click());
                    let active = i == d.active;
                    fill(
                        ui,
                        row,
                        if active {
                            BAR
                        } else if resp.hovered() {
                            TAB
                        } else {
                            SIDE
                        },
                    );
                    if active {
                        fill(ui, rect(row.left(), row.bottom() - 2., width, 2.), BLUE);
                    }
                    let icon = match p.view {
                        View::Pseudocode => ic::FUNCTION,
                        View::Assembly => ic::CODE,
                        View::Hex => ic::BINARY,
                    };
                    label(
                        ui,
                        row.left() + 9.,
                        row.center().y,
                        icon,
                        14.,
                        if active { BLUE } else { FAINT },
                    );
                    fit(
                        ui,
                        row.left() + 31.,
                        row.center().y,
                        width - 59.,
                        &name,
                        12.5,
                        if active { TEXT } else { DIM },
                    );
                    let hit = rect(row.right() - 23., row.top() + 3., 20., 22.);
                    if resp.middle_clicked()
                        || tool(ui, hit, ic::X, FAINT, &format!("Close tab {}", i + 1))
                    {
                        close = Some(i);
                    } else if resp.clicked() {
                        activate = Some(i);
                    }
                    if active && ui.data(|m| m.get_temp::<usize>(ui.id().with("last"))) != Some(i) {
                        resp.scroll_to_me(None);
                        ui.data_mut(|m| m.insert_temp(ui.id().with("last"), i));
                    }
                    resp.on_hover_text(format!("{name}   {:#x}", p.address));
                }
            });
        });
    if let Some(i) = close {
        d.close_tab(i)
    } else if let Some(i) = activate {
        d.activate(i)
    }
    if tool(
        ui,
        rect(r.right() - 32., r.top() + 1., 29., 26.),
        ic::PLUS,
        DIM,
        "Duplicate current tab",
    ) {
        d.duplicate();
    }
}

#[derive(Default)]
pub struct Commands {
    pub open: bool,
    query: String,
    selected: usize,
    recording: Option<usize>,
    conflict: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    ToggleView,
    Decompile,
    References,
    Back,
    Forward,
    Strings,
    ToggleNav,
    ToggleInspector,
    MoveNav,
    MoveInspector,
    FloatNav,
    FloatInspector,
    Bytes,
    ResetLayout,
    ResetShortcuts,
    Bookmark,
    Find,
    GoTo,
    Open,
    Assistant,
}
const ACTIONS: &[(Action, &str, &str)] = &[
    (Action::NewTab, "New tab", "Cmd+T"),
    (Action::CloseTab, "Close tab", "Cmd+W"),
    (Action::NextTab, "Next tab", "Ctrl+Tab"),
    (Action::PreviousTab, "Previous tab", "Ctrl+Shift+Tab"),
    (Action::ToggleView, "Toggle assembly and pseudocode", "Tab"),
    (Action::Decompile, "Decompile", "F5"),
    (Action::References, "Show cross-references", "X"),
    (Action::Back, "Go back", "Alt+Left"),
    (Action::Forward, "Go forward", "Alt+Right"),
    (Action::Strings, "Show strings", "Shift+F12"),
    (Action::ToggleNav, "Toggle navigator", ""),
    (Action::ToggleInspector, "Toggle inspector", ""),
    (Action::MoveNav, "Move navigator left or right", ""),
    (Action::MoveInspector, "Move inspector to top or bottom", ""),
    (Action::FloatNav, "Float or dock navigator", ""),
    (Action::FloatInspector, "Float or dock inspector", ""),
    (Action::Bytes, "Toggle instruction bytes", ""),
    (Action::ResetLayout, "Reset panel layout", ""),
    (Action::ResetShortcuts, "Restore default shortcuts", ""),
    (Action::Bookmark, "Toggle bookmark", "Cmd+B"),
    (Action::Find, "Find in navigator", "Cmd+F"),
    (Action::GoTo, "Go to address", "Cmd+G"),
    (Action::Open, "Open binary", "Cmd+O"),
    (Action::Assistant, "Toggle AI assistant", "Cmd+Shift+A"),
];
fn chord(key: Key, m: Modifiers) -> String {
    let command = m.command || m.mac_cmd;
    format!(
        "{}{}{}{}{}",
        if command && !(m.ctrl && key == Key::Tab) {
            "Cmd+"
        } else {
            ""
        },
        if m.ctrl && (!command || key == Key::Tab) {
            "Ctrl+"
        } else {
            ""
        },
        if m.alt { "Alt+" } else { "" },
        if m.shift { "Shift+" } else { "" },
        key.name()
    )
}
fn binding(p: &Prefs, i: usize) -> &str {
    p.bindings
        .get(ACTIONS[i].1)
        .map_or(ACTIONS[i].2, String::as_str)
}
impl Commands {
    pub fn show(&mut self) {
        *self = Self {
            open: true,
            ..Default::default()
        };
    }
    pub fn input(&mut self, ctx: &Context, p: &mut Prefs, blocked: bool) -> Option<Action> {
        if blocked {
            return None;
        }
        if !self.open
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::P))
        {
            self.show();
            return None;
        }
        let press = ctx.input(|i| {
            i.events.iter().find_map(|ev| match ev {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    repeat: false,
                    ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        if !self.open {
            let (k, m) = press?;
            if editing_text(ctx) && !m.command {
                return None;
            }
            let shortcut = chord(k, m);
            let index = (0..ACTIONS.len()).find(|&i| binding(p, i) == shortcut)?;
            ctx.input_mut(|i| i.consume_key(m, k));
            return Some(ACTIONS[index].0);
        }
        let mut choice = None;
        let capture = self.recording;
        if let Some(i) = capture
            && let Some((k, m)) = press
        {
            let shortcut = chord(k, m);
            if k == Key::Escape {
                self.recording = None;
            } else if shortcut == "Cmd+Shift+P"
                || matches!(shortcut.as_str(), "Cmd+C" | "Cmd+A" | "Cmd+V" | "Cmd+X")
                || (0..ACTIONS.len()).any(|j| i != j && binding(p, j) == shortcut)
            {
                self.conflict = "Shortcut already in use".into();
            } else {
                p.bindings.insert(ACTIONS[i].1.into(), shortcut);
                self.recording = None;
                self.conflict.clear();
            }
            ctx.input_mut(|i| i.consume_key(m, k));
        }
        let response = Modal::new(Id::new("commands")).show(ctx, |ui| {
            ui.set_width(482.);
            ui.horizontal(|ui| {
                ui.strong("Commands");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.small("Click a shortcut to reassign it");
                });
            });
            ui.add_space(6.);
            if let Some(i) = self.recording {
                ui.label(format!("{}   ·   Press a shortcut or Esc", ACTIONS[i].1));
                if !self.conflict.is_empty() {
                    ui.colored_label(NUMBER, &self.conflict);
                }
                return;
            }
            let field = ui.add(
                TextEdit::singleline(&mut self.query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Search commands…"),
            );
            field.request_focus();
            if field.changed() {
                self.selected = 0;
            }
            let q = self.query.to_lowercase();
            let items: Vec<_> = (0..ACTIONS.len())
                .filter(|&i| ACTIONS[i].1.to_lowercase().contains(&q))
                .collect();
            let step = ui.input(|i| {
                i.key_pressed(Key::ArrowDown) as isize - i.key_pressed(Key::ArrowUp) as isize
            });
            self.selected = self
                .selected
                .saturating_add_signed(step)
                .min(items.len().saturating_sub(1));
            if capture.is_none() && ui.input(|i| i.key_pressed(Key::Enter)) {
                choice = items.get(self.selected).copied();
            }
            ui.separator();
            if items.is_empty() {
                ui.label("No matching commands");
            }
            ScrollArea::vertical().max_height(307.).show(ui, |ui| {
                for (row, &i) in items.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let (rect, button) =
                            ui.allocate_exact_size(vec2(333., 28.), Sense::click());
                        if row == self.selected || button.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                3.,
                                if row == self.selected { SEL } else { BAR },
                            );
                        }
                        let icon = match i {
                            0..=3 => ic::COPY,
                            4 | 5 => ic::FUNCTION,
                            6 => ic::LINK,
                            7 => ic::ARROW_LEFT,
                            8 => ic::ARROW_RIGHT,
                            10 | 12 | 14 => ic::SIDEBAR,
                            11 | 13 | 15 => ic::SQUARE_HALF_BOTTOM,
                            19 => ic::BOOKMARK_SIMPLE,
                            20 => ic::MAGNIFYING_GLASS,
                            21 => ic::CROSSHAIR,
                            22 => ic::FOLDER_OPEN,
                            _ => ic::COMMAND,
                        };
                        label(
                            ui,
                            rect.left() + 8.,
                            rect.center().y,
                            icon,
                            15.,
                            if row == self.selected { BLUE } else { FAINT },
                        );
                        label(
                            ui,
                            rect.left() + 34.,
                            rect.center().y,
                            ACTIONS[i].1,
                            13.,
                            TEXT,
                        );
                        if button.clicked() {
                            choice = Some(i);
                        }
                        if row == self.selected && (step != 0 || field.changed()) {
                            button.scroll_to_me(None);
                        }
                        let b = binding(p, i);
                        if ui
                            .add_sized(
                                [121., 25.],
                                Button::new(
                                    RichText::new(if b.is_empty() { "Assign…" } else { b })
                                        .size(12.)
                                        .color(if b.is_empty() { FAINT } else { TEXT }),
                                )
                                .fill(TAB),
                            )
                            .clicked()
                        {
                            self.recording = Some(i);
                            self.conflict.clear();
                        }
                    });
                }
            });
        });
        if choice.is_some() || (capture.is_none() && response.should_close()) {
            self.open = false;
        }
        choice.map(|i| ACTIONS[i].0)
    }
}

impl Prefs {
    pub fn reset(&mut self) {
        let bindings = std::mem::take(&mut self.bindings);
        *self = Self {
            bindings,
            ..Default::default()
        };
    }
    pub fn defaults(&mut self) {
        self.bindings.clear();
    }
}
pub fn floating(
    ctx: &Context,
    name: &str,
    saved: &mut Option<[f32; 4]>,
    default: [f32; 4],
    floating: &mut bool,
    draw: impl FnOnce(&mut Ui),
) {
    let [x, y, w, h] = saved.unwrap_or(default);
    let mut open = true;
    if let Some(win) = Window::new(name)
        .default_pos(pos2(x, y))
        .default_size(vec2(w, h))
        .min_size(if name == "Navigator" {
            vec2(230., 180.)
        } else {
            vec2(500., 90.)
        })
        .resizable(true)
        .collapsible(false)
        .open(&mut open)
        .show(ctx, |ui| {
            let r = ui.available_rect_before_wrap();
            ui.allocate_rect(r, Sense::hover());
            let mut inner = child(ui, r, name);
            draw(&mut inner);
            r.size()
        })
        && let Some(size) = win.inner
    {
        let pos = win.response.rect.min;
        *saved = Some([pos.x, pos.y, size.x, size.y]);
    }
    if !open {
        *floating = false;
    }
}
pub fn preview(ui: &mut Ui, d: &Document, address: u64, name: &str) {
    ui.set_max_width(490.);
    ui.colored_label(GOLD, name);
    ui.monospace(format!("{address:#x}"));
    if let Some(code) = d.analysis.preview(address) {
        ui.separator();
        for line in code.lines.iter().take(6) {
            ui.monospace(line.chars().take(82).collect::<String>());
        }
    } else if d.section(address).is_some_and(|s| s.code)
        && let Ok(l) = d.data.borrow_dependent().disassemble(Some(address), 4)
    {
        ui.separator();
        for i in l.instructions {
            ui.monospace(i.text);
        }
    }
}

// Toolbar handles remain reachable when the corresponding pane is hidden.
pub fn handle(ui: &Ui, button: Rect, nav: bool, p: &mut Prefs, l: &mut workspace::LayoutState) {
    let (name, symbol, hidden, float, other, labels) = if nav {
        (
            "Navigator",
            ic::SIDEBAR,
            &mut l.hide_nav,
            &mut p.nav_float,
            &mut p.nav_right,
            ["Dock left", "Dock right"],
        )
    } else {
        (
            "Inspector",
            ic::SQUARE_HALF_BOTTOM,
            &mut l.hide_dock,
            &mut p.dock_float,
            &mut p.dock_top,
            ["Dock bottom", "Dock top"],
        )
    };
    let response = ui
        .interact(button, ui.id().with(name), Sense::click_and_drag())
        .on_hover_text(format!(
            "{name}   ·   Click to toggle, drag or right-click to dock"
        ));
    if response.hovered() || response.dragged() {
        fill(ui, button, LINE);
    }
    ui.painter().text(
        button.center(),
        Align2::CENTER_CENTER,
        symbol,
        FontId::proportional(18.),
        if *hidden { FAINT } else { BLUE },
    );
    if response.clicked() {
        *hidden ^= true;
    }
    response.context_menu(|ui| {
        ui.strong(name);
        ui.separator();
        for (i, title) in labels.into_iter().chain(["Float"]).enumerate() {
            if ui
                .selectable_label(
                    !*hidden
                        && if i == 2 {
                            *float
                        } else {
                            !*float && *other == (i == 1)
                        },
                    title,
                )
                .clicked()
            {
                *hidden = false;
                *float = i == 2;
                if !*float {
                    *other = i == 1;
                }
                ui.close();
            }
        }
        if ui.button("Hide").clicked() {
            *hidden = true;
            ui.close();
        }
    });
    if (response.dragged() || response.drag_stopped())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let mut area = ui.max_rect();
        area.min.y += 66.;
        area.max.y -= 23.;
        let ratio = if nav {
            (pos.x - area.left()) / area.width()
        } else {
            1. - (pos.y - area.top()) / area.height()
        };
        let center = (0.28..0.72).contains(&ratio);
        let far = ratio >= 0.72;
        let drop = if center {
            Rect::from_center_size(
                area.center(),
                if nav {
                    vec2(300., 330.)
                } else {
                    vec2(540., 190.)
                },
            )
        } else if nav {
            rect(
                if far {
                    area.right() - 270.
                } else {
                    area.left()
                },
                area.top(),
                270.,
                area.height(),
            )
        } else {
            rect(
                area.left(),
                if far {
                    area.top()
                } else {
                    area.bottom() - 142.
                },
                area.width(),
                142.,
            )
        };
        let paint = ui
            .ctx()
            .layer_painter(LayerId::new(Order::Tooltip, Id::new("dock_preview")));
        paint.rect_filled(drop, 3., Color32::from_rgba_unmultiplied(49, 134, 221, 92));
        paint.rect_stroke(drop, 3., Stroke::new(1_f32, BLUE), StrokeKind::Inside);
        paint.text(
            drop.center(),
            Align2::CENTER_CENTER,
            if center {
                "Float"
            } else {
                labels[far as usize]
            },
            FontId::proportional(16.),
            TEXT,
        );
        if response.drag_stopped() {
            *hidden = false;
            *float = center;
            if !center {
                *other = far;
            }
        }
    }
}
