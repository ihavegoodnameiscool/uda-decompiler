use super::{model::*, paint::*};
use eframe::egui::*;
use egui_phosphor::regular as ic;

#[derive(Clone)]
pub struct Anchor {
    pub entry: u64,
    pub first: usize,
    pub last: usize,
    pub revision: u64,
}
#[derive(Default)]
pub struct LayoutState {
    pub improve: bool,
    pub asking: Option<Anchor>,
    pub explanation: Option<(Anchor, String)>,
    pub inspecting: Vec<u64>,
    pub hide_nav: bool,
    pub hide_dock: bool,
    pub hide_bytes: bool,
    pub offset: Option<Vec2>,
    pub token: String,
    pub cursor: Option<usize>,
    pub selection: crate::selection::Selection,
    dock_tab: usize,
    pub requested_tab: Option<usize>,
    pub picker: Option<usize>,
    pub log: Vec<String>,
}

impl LayoutState {
    pub fn opened(&mut self, d: &Document) {
        self.explanation = None;
        self.asking = None;
        self.inspecting.clear();
        self.improve = false;
        self.picker = None;
        self.selection = Default::default();
        self.offset = None;
        self.token.clear();
        self.cursor = None;
        let info = d.info();
        self.log = vec![
            format!("Opened  {}", d.path.display()),
            format!(
                "Loaded  {}  ·  {}  ·  {} bytes  ·  {} sections",
                info.format,
                info.architecture,
                info.size,
                info.sections.len()
            ),
            format!("Indexed {} named symbols", d.names.len()),
            match &d.listing {
                Some(l) => format!(
                    "Decoded {} instructions at {:#x}",
                    l.instructions.len(),
                    d.position.address
                ),
                None => format!("Showing bytes at {:#x}", d.position.address),
            },
        ];
    }
    pub fn select(&mut self, subject: &str) -> serde_json::Value {
        match subject {
            "strings" | "functions" | "bookmarks" => {
                self.hide_nav = false;
                self.requested_tab = Some(match subject {
                    "strings" => 2,
                    "functions" => 0,
                    _ => 3,
                });
            }
            "output" | "selection" | "file" | "references" => {
                self.hide_dock = false;
                self.dock_tab = match subject {
                    "output" => 0,
                    "selection" => 1,
                    "file" => 2,
                    _ => 3,
                };
            }
            "hide_inspector" => self.hide_dock = true,
            "hide_navigator" => self.hide_nav = true,
            "bytes_on" | "bytes_off" => {
                self.hide_bytes = subject == "bytes_off";
                self.selection = Default::default();
            }
            _ => return serde_json::json!({"error":"Unknown panel"}),
        }
        serde_json::json!({"requested":subject})
    }
    pub fn show_refs(&mut self) {
        self.hide_dock = false;
        self.dock_tab = 3;
    }
    pub fn dock(&mut self, ui: &mut Ui, d: &Document) -> Option<Position> {
        let mut jump = None;
        let r = ui.max_rect();
        let y = r.top();
        fill(ui, rect(r.left(), y, r.width(), 26.), TAB);
        let mut x = r.left();
        for (i, (name, w)) in [
            ("Output", 84.),
            ("Selection", 94.),
            ("File information", 132.),
            ("References   X", 112.),
        ]
        .into_iter()
        .enumerate()
        {
            if tab(ui, rect(x, y, w, 26.), name, self.dock_tab == i) {
                self.dock_tab = i;
                if i == 3 {
                    self.picker = Some(0);
                }
            }
            x += w;
        }
        let a = d.position.address;
        let refs = References::new(d);
        let n = refs.len();
        fit(
            ui,
            r.left() + 432.,
            y + 13.,
            r.width() - 504.,
            &d.analysis.status,
            12.,
            DIM,
        );
        if !d.analysis.finished {
            fill(
                ui,
                rect(
                    r.left() + 432.,
                    y + 24.,
                    (r.width() - 504.).max(0.) * d.analysis.progress,
                    2.,
                ),
                BLUE,
            );
        }
        let s = d.section(a).unwrap();
        let info = d.info();
        let lines;
        let content = match self.dock_tab {
            0 => self.log.as_slice(),
            3 => {
                lines = vec![refs.empty_message().to_string()];
                &lines
            }
            1 => {
                let offset = a - s.address;
                lines = vec![
                    format!("Address       {a:#x}     {}+{offset:#x}", s.name),
                    format!("File offset   {:#x}", s.file_offset.unwrap() + offset),
                    format!("Symbol        {}", d.name(a).map_or("—", |name| &name.full)),
                    if let Some(i) = d
                        .listing
                        .as_ref()
                        .and_then(|l| l.instructions.iter().find(|i| i.address == a))
                    {
                        format!(
                            "Instruction   {}     {:02X?}   ({} bytes)",
                            i.text,
                            i.bytes,
                            i.bytes.len()
                        )
                    } else {
                        let b = d.bytes(s).unwrap()[offset as usize];
                        format!("Byte          0x{b:02X}   {b} decimal   {b:08b} binary")
                    },
                ];
                &lines
            }
            _ => {
                lines = vec![
                    format!("File          {}", d.path.display()),
                    format!(
                        "Format        {}   {}   {} endian   {} bytes",
                        info.format,
                        info.architecture,
                        if info.little_endian { "Little" } else { "Big" },
                        info.size
                    ),
                    format!(
                        "Entry point   {}",
                        info.entry
                            .map_or_else(|| "None".into(), |a| format!("{a:#x}"))
                    ),
                    format!("SHA-256       {}", info.sha256),
                ];
                &lines
            }
        };
        if tool(
            ui,
            rect(r.right() - 60., y, 28., 26.),
            ic::COPY,
            DIM,
            "Copy pane contents",
        ) {
            let text = if self.dock_tab == 3 && n > 0 {
                (0..n).map(|i| refs.row(i).1).collect::<Vec<_>>().join("\n")
            } else {
                content.join("\n")
            };
            ui.ctx().copy_text(text);
        }
        if tool(
            ui,
            rect(r.right() - 30., y, 28., 26.),
            ic::X,
            DIM,
            "Close bottom pane",
        ) {
            self.hide_dock = true;
        }
        let mut body = child(
            ui,
            rect(r.left() + 10., y + 31., r.width() - 10., r.height() - 32.),
            "dock_body",
        );
        if self.dock_tab == 3 && n > 0 {
            ScrollArea::both()
                .id_salt(("refs", a))
                .show_rows(&mut body, 19., n, |ui, range| {
                    for i in range {
                        let (address, text) = refs.row(i);
                        let response = ui
                            .add(
                                Label::new(RichText::new(text).monospace().size(12.5).color(BLUE))
                                    .extend()
                                    .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if response.clicked() {
                            jump = Some(Position {
                                address,
                                view: View::Assembly,
                            });
                        }
                    }
                });
            return jump;
        }
        ScrollArea::both()
            .id_salt(self.dock_tab)
            .stick_to_bottom(self.dock_tab == 0)
            .auto_shrink([false, false])
            .show_rows(&mut body, 17., content.len(), |ui, range| {
                for text in &content[range] {
                    ui.add(
                        Label::new(RichText::new(text).monospace().size(12.5).color(DIM))
                            .extend()
                            .selectable(true),
                    );
                    ui.add_space(2.);
                }
            });
        jump
    }
}

pub fn status(ui: &Ui, d: &Document, w: f32, y: f32) {
    fill(ui, rect(0., y, w, 23.), BAR);
    let a = d.position.address;
    let s = d.section(a).unwrap();
    let off = s.file_offset.unwrap() + (a - s.address);
    let y = y + 11.;
    mono(ui, 10., y, &format!("VA  {a:016X}"), 12., TEXT);
    mono(ui, 195., y, &format!("File  {off:08X}"), 12., DIM);
    for x in [182., 337., w - 115.] {
        line(ui, x, y - 8., 1., 16.);
    }
    let size = d
        .listing
        .as_ref()
        .and_then(|l| l.instructions.iter().find(|i| i.address == a))
        .map_or_else(
            || {
                d.string_index(a).map_or(1, |idx| {
                    let s = &d.strings[idx];
                    s.text.len() * if s.wide { 2 } else { 1 }
                })
            },
            |i| i.bytes.len(),
        );
    fit(
        ui,
        349.,
        y,
        w - 480.,
        format!(
            "{} + {:#x}     ·     {size} byte{}     ·     {}",
            s.name,
            a - s.address,
            if size == 1 { "" } else { "s" },
            if d.string_index(a).is_some() || d.analysis.function_at(a).is_some() {
                d.describe(a)
            } else {
                d.name(a).map_or_else(String::new, |n| n.full.clone())
            }
        )
        .trim_end_matches("     ·     "),
        12.,
        DIM,
    );
    let text = if d.analysis.finished {
        "Read only".to_string()
    } else {
        format!("Indexing {:.0}%", d.analysis.progress * 100.)
    };
    label(
        ui,
        w - 106.,
        y,
        &text,
        12.,
        if d.analysis.finished { DIM } else { BLUE },
    );
}

const CODE: Color32 = rgb(0x689add);
const DATA: Color32 = rgb(0xc9a66c);
const OTHER: Color32 = rgb(0x52565d);
pub fn file_map(ui: &Ui, d: &Document, w: f32) -> Option<Position> {
    fill(ui, rect(0., 37., w, 29.), TAB);
    let bar = rect(9., 44., w - 234., 14.);
    fill(ui, bar, OTHER);
    let scale = bar.width() as f64 / d.info().size as f64;
    let at = |offset: u64| bar.left() + (offset as f64 * scale) as f32;
    let mut jump = None;
    let resp = ui.interact(bar, ui.id().with("map"), Sense::click_and_drag());
    let pointer = resp.interact_pointer_pos().or_else(|| resp.hover_pos());
    for s in &d.info().sections {
        let Some(start) = s.file_offset else { continue };
        let length = s.size.min(s.file_size);
        if length == 0 || d.bytes(s).is_none() {
            continue;
        }
        let w = at(start + length) - at(start);
        let area = rect(at(start), bar.top(), w, bar.height());
        fill(ui, area, if s.code { CODE } else { DATA });
        if w > 2. {
            fill(ui, rect(area.left(), bar.top(), 1., bar.height()), TAB);
        }
        if !resp.dragged() && resp.hovered() && resp.hover_pos().is_some_and(|p| area.contains(p)) {
            let tip = format!(
                "{}    {:#x}    {} bytes\nClick to open this section",
                s.name, s.address, length
            );
            resp.clone().on_hover_text(tip);
            ui.painter()
                .rect_stroke(area, 0, Stroke::new(1_f32, TEXT), StrokeKind::Inside);
            if resp.clicked() {
                jump = Some(Position {
                    address: s.address,
                    view: View::Assembly,
                });
            }
        }
    }
    if (resp.dragged() || resp.drag_stopped())
        && let Some(p) = pointer
    {
        let x = p.x.clamp(bar.left(), bar.right());
        let byte = (((x - bar.left()) as f64 / scale) as u64).min(d.info().size.saturating_sub(1));
        if let Some((s, off)) = d.info().sections.iter().find_map(|s| {
            Some((
                s,
                byte.checked_sub(s.file_offset?)
                    .filter(|&n| n < s.size.min(s.file_size))?,
            ))
        }) {
            let addr = s.address.saturating_add(off);
            let address = if s.code {
                d.analysis
                    .functions
                    .get(d.analysis.function_at(addr).unwrap_or(usize::MAX))
                    .map_or(addr, |f| f.address)
            } else {
                addr
            };
            fill(ui, rect(x, bar.top() - 1., 1., bar.height() + 2.), TEXT);
            resp.clone()
                .on_hover_text_at_pointer(format!("{}   {address:#x}", s.name));
            if resp.drag_stopped() {
                jump = Some(Position {
                    address,
                    view: if s.code && d.analysis.function_at(address).is_none() {
                        View::Hex
                    } else {
                        View::Assembly
                    },
                });
            }
        }
    }
    if !d.analysis.finished {
        fill(
            ui,
            rect(bar.left(), bar.bottom() + 2., bar.width(), 2.),
            LINE,
        );
        fill(
            ui,
            rect(
                bar.left(),
                bar.bottom() + 2.,
                bar.width() * d.analysis.progress,
                2.,
            ),
            TEAL,
        );
    }
    let a = d.position.address;
    let s = d.section(a).unwrap();
    let x = at(s.file_offset.unwrap() + (a - s.address));
    fill(
        ui,
        rect(x - 1., bar.top() - 2., 2., bar.height() + 4.),
        Color32::WHITE,
    );
    ui.painter().add(Shape::convex_polygon(
        vec![pos2(x - 4., 41.), pos2(x + 4., 41.), pos2(x, 47.)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    for (x, t, c) in [
        (w - 208., "Code", CODE),
        (w - 147., "Data", DATA),
        (w - 90., "Other", OTHER),
    ] {
        fill(ui, rect(x, 46., 10., 10.), c);
        label(ui, x + 15., 51., t, 12., DIM);
    }
    fill(ui, rect(0., 65., w, 1.), EDGE);
    jump
}

// Preserve both the namespace and the distinguishing suffix of long Rust paths.
fn symbol_name(ui: &Ui, name: &Name, y: f32, width: f32) {
    let measure = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.into(), FontId::proportional(13.), TEXT)
            .size()
            .x
    };
    let Some(prefix) = name
        .full
        .strip_suffix(&name.short)
        .filter(|p| !p.is_empty())
    else {
        fit(
            ui,
            ui.max_rect().left() + 28.,
            y,
            width,
            &name.full,
            13.,
            TEXT,
        );
        return;
    };
    let short = measure(&name.short);
    let available = (width - short).max(width * 0.34);
    let prefix_width = measure(prefix).min(available);
    fit(
        ui,
        ui.max_rect().left() + 28.,
        y,
        prefix_width + 0.5,
        prefix,
        13.,
        DIM,
    );
    fit(
        ui,
        ui.max_rect().left() + 28. + prefix_width,
        y,
        width - prefix_width,
        &name.short,
        13.,
        TEXT,
    );
}

#[derive(Default)]
pub struct Navigation {
    pub inspecting: Vec<u64>,
    note_revision: u64,
    tab: usize,
    symbols: bool,
    indexed: usize,
    pending_enter: bool,
    filter: String,
    matches: Vec<usize>,
    initialized: bool,
    descending: bool,
    last: Option<usize>,
}
impl Navigation {
    pub fn select(&mut self, tab: usize) {
        *self = Self {
            tab,
            ..Default::default()
        };
    }
    pub fn open_strings(&mut self) {
        self.tab = 2;
        self.filter.clear();
        self.initialized = false;
        self.descending = false;
    }
    pub fn render(&mut self, ui: &mut Ui, d: &Document, focus: bool) -> Option<Position> {
        let r = ui.max_rect();
        let top = r.top();
        let left = r.left();
        let w = r.width();
        fill(ui, rect(left, top, w, 29.), TAB);
        let mut reset = !self.initialized || self.note_revision != d.book.revision;
        self.note_revision = d.book.revision;
        let toggle = rect(left, top + 65., w * 0.5, 22.);
        if self.tab == 0
            && tool(
                ui,
                toggle,
                if self.symbols {
                    "Show functions"
                } else {
                    "All symbols"
                },
                BLUE,
                "Switch between discovered functions and all symbols",
            )
        {
            self.symbols = !self.symbols;
            reset = true;
        }
        let functions = !self.symbols;
        let names = if functions {
            &d.analysis.functions
        } else {
            &d.names
        };
        for (i, title) in [
            if functions {
                if w < 270. { "Funcs" } else { "Functions" }
            } else {
                "Symbols"
            },
            "Sections",
            "Strings",
            if w < 288. { "Marks" } else { "Bookmarks" },
        ]
        .iter()
        .enumerate()
        {
            let width = w / 4.;
            if tab(
                ui,
                rect(left + i as f32 * width, top, width, 29.),
                title,
                self.tab == i,
            ) {
                self.tab = i;
                self.filter.clear();
                self.descending = false;
                reset = true;
            }
        }
        let response = field(
            ui,
            rect(left + 6., top + 35., w - 12., 25.),
            "filter",
            &mut self.filter,
            &format!(
                "Filter {}",
                [
                    if functions { "functions" } else { "symbols" },
                    "sections",
                    "strings",
                    "bookmarks"
                ][self.tab]
            ),
            focus,
        );
        reset |= response.changed();
        let query = self.filter.to_lowercase();
        self.initialized = true;
        if reset {
            self.pending_enter = false;
        }
        // Keep the UI responsive even when a search misses every name.
        // Results are append-only within a query. A new edit abandons the
        // previous scan without keeping a queue of stale filters.
        let mut pending = false;
        if matches!(self.tab, 0 | 2) {
            let count = if self.tab == 0 {
                names.len()
            } else {
                d.strings.len()
            };
            if reset || self.indexed > count {
                self.matches.clear();
                self.indexed = 0;
            }
            if query.is_empty() {
                self.matches.extend(self.indexed..count);
                self.indexed = count;
            } else {
                let start = std::time::Instant::now();
                let mut scratch = String::new();
                while self.indexed < count {
                    let end = (self.indexed + 1024).min(count);
                    self.matches.extend((self.indexed..end).filter(|&i| {
                        let text = if self.tab == 0 {
                            d.book
                                .aliases
                                .get(&names[i].address)
                                .unwrap_or(&names[i].full)
                                .as_str()
                        } else {
                            d.strings[i].text.as_str()
                        };
                        if text.is_ascii() {
                            scratch.clear();
                            scratch.push_str(text);
                            scratch.make_ascii_lowercase();
                            scratch.contains(&query)
                        } else {
                            text.to_lowercase().contains(&query)
                        }
                    }));
                    self.indexed = end;
                    if start.elapsed() >= std::time::Duration::from_micros(1600) {
                        break;
                    }
                }
                pending = self.indexed < count;
                if pending {
                    ui.ctx().request_repaint();
                }
            }
        } else if reset || self.tab == 3 {
            self.matches = if self.tab == 1 {
                d.info()
                    .sections
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.name.to_lowercase().contains(&query))
                    .map(|(i, _)| i)
                    .collect()
            } else {
                d.marks
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| format!("{a:#x}").contains(&query))
                    .map(|(i, _)| i)
                    .collect()
            };
        }
        let n = self.matches.len();
        let header = rect(left, top + 65., w, 22.);
        let header = if self.tab == 0 {
            rect(left + w * 0.5, top + 65., w * 0.5, 22.)
        } else {
            header
        };
        fill(ui, header, BAR);
        let order = if self.descending {
            ic::CARET_DOWN
        } else {
            ic::CARET_UP
        };
        label(
            ui,
            header.left() + 9.,
            top + 76.,
            &format!(
                "{}  {}",
                ["", "Section", "String", "Bookmark"][self.tab],
                order
            ),
            12.,
            DIM,
        );
        if ui
            .interact(header, ui.id().with("order"), Sense::click())
            .on_hover_text("Reverse file order")
            .clicked()
        {
            self.descending ^= true;
            reset = true;
        }
        ui.painter().text(
            pos2(left + w - 10., top + 76.),
            Align2::RIGHT_CENTER,
            if pending {
                format!("{n}…")
            } else {
                n.to_string()
            },
            FontId::proportional(12.),
            DIM,
        );
        if n == 0 {
            fit(
                ui,
                left + 12.,
                top + 108.,
                w - 24.,
                if pending {
                    "Searching…"
                } else if self.tab == 3 && query.is_empty() {
                    "Double-click an instruction to bookmark it"
                } else {
                    "No matches"
                },
                13.,
                DIM,
            );
        }
        let mut sub = child(ui, rect(left, top + 87., w, r.height() - 87.), "navigator");
        let mut scroll = ScrollArea::vertical().id_salt(self.tab);
        let a = d.position.address;
        let current = match self.tab {
            0 if functions => d.analysis.function_at(a),
            0 => d
                .names
                .partition_point(|s| s.address <= a)
                .checked_sub(1)
                .filter(|&i| {
                    d.section(a)
                        .is_some_and(|s| span(s, d.names[i].address).is_some())
                }),
            1 => d.info().sections.iter().position(|s| span(s, a).is_some()),
            2 => d.string_index(a),
            _ => d.marks.iter().position(|&v| v == a),
        };
        let to_row = |i: usize| if self.descending { n - 1 - i } else { i };
        if reset {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        if (reset || self.last != current)
            && query.is_empty()
            && let Some(idx) = current
            && let Ok(i) = self.matches.binary_search(&idx)
        {
            scroll = scroll.vertical_scroll_offset(to_row(i).saturating_sub(5) as f32 * 20.);
        }
        self.last = current;
        self.pending_enter |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let first = self.pending_enter && (!pending || (n > 0 && !self.descending));
        if first {
            self.pending_enter = false;
        }
        let mut jump = if first && matches!(self.tab, 0 | 2) && n > 0 {
            Some(Position {
                address: if self.tab == 2 {
                    d.strings[self.matches[to_row(0)]].address
                } else {
                    names[self.matches[to_row(0)]].address
                },
                view: View::Assembly,
            })
        } else {
            None
        };
        scroll.show_rows(&mut sub, 20., n, |ui, range| {
            for row in range {
                let idx = self.matches[to_row(row)];
                let (address, name, icon, color) = match self.tab {
                    0 => {
                        let s = &names[idx];
                        (s.address, s.full.as_str(), ic::BRACKETS_ANGLE, BLUE)
                    }
                    1 => {
                        let s = &d.info().sections[idx];
                        (
                            s.address,
                            s.name.as_str(),
                            ic::STACK,
                            if s.code { BLUE } else { GOLD },
                        )
                    }
                    2 => {
                        let s = &d.strings[idx];
                        (
                            s.address,
                            s.text.as_str(),
                            if s.wide { "W" } else { "A" },
                            TEAL,
                        )
                    }
                    _ => {
                        let a = *d.marks.iter().nth(idx).unwrap();
                        (
                            a,
                            d.name(a).map_or("Bookmark", |n| &n.full),
                            ic::BOOKMARK,
                            GOLD,
                        )
                    }
                };
                let (row_rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 20.), Sense::click());
                let y = row_rect.center().y;
                let active = current == Some(idx);
                if active || resp.hovered() {
                    fill(ui, row_rect, if active { ACTIVE } else { BAR });
                }
                label(
                    ui,
                    left + 8.,
                    y,
                    icon,
                    14.,
                    if active { TEXT } else { color },
                );
                let space = if self.tab == 0 || self.tab == 2 {
                    0.
                } else {
                    123.
                };
                if self.tab == 0 {
                    if self.inspecting.contains(&address) {
                        fill(
                            ui,
                            rect(row_rect.left(), row_rect.top(), 3., row_rect.height()),
                            TEAL,
                        );
                        ui.painter().circle_filled(
                            row_rect.right_center() - vec2(6., 0.),
                            3.,
                            TEAL,
                        );
                    }
                    if let Some(alias) = d.book.aliases.get(&address) {
                        fit(
                            ui,
                            ui.max_rect().left() + 28.,
                            y,
                            row_rect.width() - 36.,
                            alias,
                            13.,
                            TEAL,
                        );
                    } else {
                        symbol_name(ui, &names[idx], y, row_rect.width() - 36.);
                    }
                } else {
                    fit(
                        ui,
                        ui.max_rect().left() + 28.,
                        y,
                        row_rect.width() - 36. - space,
                        name,
                        13.,
                        TEXT,
                    );
                }
                if self.tab != 0 && self.tab != 2 {
                    mono(
                        ui,
                        row_rect.right() - 124.,
                        y,
                        &format!("{address:016X}"),
                        11.5,
                        DIM,
                    );
                }
                resp.context_menu(|ui| {
                    if self.tab == 0 && ui.button("Decompile").clicked() {
                        jump = Some(Position {
                            address,
                            view: View::Pseudocode,
                        });
                        ui.close();
                    }
                    if ui.button("Copy address").clicked() {
                        ui.ctx().copy_text(format!("{address:#x}"));
                        ui.close();
                    }
                    if ui.button("Copy name").clicked() {
                        ui.ctx().copy_text(name.to_string());
                        ui.close();
                    }
                });
                if resp
                    .on_hover_ui(|ui| super::shell::preview(ui, d, address, name))
                    .clicked()
                    || (first && row == 0)
                {
                    jump = Some(Position {
                        address,
                        view: View::Assembly,
                    });
                }
            }
        });
        jump
    }
}

struct References<'a> {
    doc: &'a Document,
    origin: u64,
    incoming: crate::analysis::Links<'a>,
    outgoing: crate::analysis::Links<'a>,
}

impl<'a> References<'a> {
    fn new(d: &'a Document) -> Self {
        let a = d.position.address;
        let origin = if d.position.view == View::Pseudocode {
            d.analysis
                .code
                .as_ref()
                .and_then(|v| v.as_ref().ok())
                .map_or(a, |c| c.entry)
        } else {
            d.string_index(a).map_or(a, |i| d.strings[i].address)
        };

        Self {
            doc: d,
            origin,
            incoming: d.analysis.incoming(origin),
            outgoing: d.analysis.outgoing(origin),
        }
    }
    fn len(&self) -> usize {
        self.incoming.len() + self.outgoing.len()
    }
    fn row(&self, i: usize) -> (u64, String) {
        let (refs_in, refs_out, origin, d) = (self.incoming, self.outgoing, self.origin, self.doc);
        if let Some(l) = refs_in.get(i) {
            (
                l.from,
                format!(
                    "From   {:<8} {:016X}    {}{}",
                    l.kind,
                    l.from,
                    d.describe(l.from),
                    if l.target != origin {
                        format!("    → string + {:#x}", l.target - origin)
                    } else {
                        String::new()
                    }
                ),
            )
        } else {
            let l = refs_out.get(i - refs_in.len()).unwrap();
            (
                l.target,
                format!(
                    "To     {:<8} {:016X}    {}",
                    l.kind,
                    l.target,
                    d.describe(l.target)
                ),
            )
        }
    }
    fn empty_message(&self) -> &'static str {
        if !self.doc.analysis.finished {
            "Still indexing. References will appear here as UDA finds them."
        } else {
            "No references indexed for this selection. Analysis may be incomplete."
        }
    }
}

impl LayoutState {
    pub fn reference_picker(&mut self, ctx: &Context, d: &Document) -> Option<Position> {
        let selected = self.picker.as_mut()?;
        let refs = References::new(d);
        let n = refs.len();
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let step = key(Key::ArrowDown) as isize - key(Key::ArrowUp) as isize;
        *selected = selected
            .saturating_add_signed(step)
            .min(n.saturating_sub(1));
        let mut follow = key(Key::Enter);
        let mut decompile = key(Key::F5);
        let mut close = false;
        let width = (ctx.content_rect().width() - 80.).min(720.);
        let dialog = Modal::new(Id::new("reference_picker"))
            .frame(
                Frame::new()
                    .fill(SIDE)
                    .stroke(Stroke::new(1_f32, LINE))
                    .inner_margin(12)
                    .corner_radius(5),
            )
            .show(ctx, |ui| {
                ui.set_width(width);
                let (head, _) = ui.allocate_exact_size(vec2(width, 51.), Sense::hover());
                let x = head.left();
                let y = head.top();
                label(
                    ui,
                    x,
                    y + 11.,
                    &format!("Cross-references  ({n})"),
                    15.,
                    TEXT,
                );
                close = tool(
                    ui,
                    rect(head.right() - 26., y - 2., 26., 26.),
                    ic::X,
                    DIM,
                    "Close   Esc",
                );
                let right = mono(ui, x, y + 35., &format!("{:016X}", refs.origin), 13., GOLD);
                fit(
                    ui,
                    right + 15.,
                    y + 35.,
                    head.right() - right - 15.,
                    &d.describe(refs.origin),
                    13.,
                    TEXT,
                );
                let height = (n.clamp(4, 10) * 24) as f32;
                Frame::new().fill(BG).show(ui, |ui| {
                    ui.set_min_size(vec2(width, height));
                    if n == 0 {
                        ui.painter().text(
                            ui.min_rect().center(),
                            Align2::CENTER_CENTER,
                            refs.empty_message(),
                            FontId::proportional(13.),
                            DIM,
                        );
                        return;
                    }
                    ui.spacing_mut().item_spacing.y = 0.;
                    let mut scroll = ScrollArea::vertical()
                        .id_salt(("picker", refs.origin))
                        .max_height(height)
                        .auto_shrink([false, false]);
                    if step != 0 || ctx.memory(|m| m.top_modal_layer().is_none()) {
                        scroll =
                            scroll.vertical_scroll_offset(selected.saturating_sub(4) as f32 * 24.);
                    }
                    scroll.show_rows(ui, 24., n, |ui, range| {
                        for i in range {
                            let (_, text) = refs.row(i);
                            let (r, response) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 24.),
                                Sense::click(),
                            );
                            if *selected == i || response.hovered() {
                                fill(ui, r, if *selected == i { SEL } else { BAR });
                            }
                            let clip = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                            clip.text(
                                r.left_center() + vec2(9., 0.),
                                Align2::LEFT_CENTER,
                                &text,
                                FontId::monospace(13.),
                                if *selected == i { TEXT } else { BLUE },
                            );
                            let response = response
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!("{text}\nDouble-click to jump"));
                            if response.clicked() {
                                *selected = i;
                                follow |= response.double_clicked();
                            }
                        }
                    });
                });
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    let code = n > 0 && d.section(refs.row(*selected).0).is_some_and(|s| s.code);
                    let (status, _) =
                        ui.allocate_exact_size(vec2(width - 240., 27.), Sense::hover());
                    fit(
                        ui,
                        status.left(),
                        status.center().y,
                        status.width(),
                        &d.analysis.status,
                        12.,
                        DIM,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        follow |= ui
                            .add_enabled(
                                n > 0,
                                Button::new("Jump   Enter").min_size(vec2(99., 27.)),
                            )
                            .clicked();
                        decompile |= ui
                            .add_enabled(
                                code,
                                Button::new("Decompile   F5").min_size(vec2(117., 27.)),
                            )
                            .clicked();
                    });
                    decompile &= code;
                });
            });
        let jump = (n > 0 && (follow || decompile)).then(|| Position {
            address: refs.row(*selected).0,
            view: if decompile {
                View::Pseudocode
            } else {
                View::Assembly
            },
        });
        if close || dialog.should_close() || jump.is_some() {
            self.picker = None;
            ctx.request_repaint();
        }
        jump
    }
}
#[cfg(test)]
impl Navigation {
    pub fn searching(&self) -> bool {
        self.pending_enter
    }
}
