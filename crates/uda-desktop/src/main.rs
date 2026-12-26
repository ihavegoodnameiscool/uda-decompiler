mod analysis;
mod assistant;
mod data;
mod listing;
mod model;
mod notebook;
mod paint;
mod pseudocode;
mod selection;
mod semantic;
mod shell;
mod workspace;
use eframe::egui::*;
use egui_phosphor::regular as ic;
use model::*;
use paint::*;
use std::{path::PathBuf, sync::mpsc};

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1360., 860.])
            .with_min_inner_size([840., 540.]),
        ..Default::default()
    };
    eframe::run_native(
        "UDA",
        opts,
        Box::new(|cc| {
            let ctx = &cc.egui_ctx;
            setup(ctx);
            let mut app = App::default();
            app.prefs = shell::Prefs::load();
            [
                app.layout.hide_nav,
                app.layout.hide_dock,
                app.layout.hide_bytes,
            ] = app.prefs.hidden;
            if let Some(path) = std::env::args_os()
                .nth(1)
                .map(PathBuf::from)
                .or_else(|| std::env::current_exe().ok())
            {
                app.load(ctx, path);
            }
            Ok(Box::new(app))
        }),
    )
}

#[derive(Default)]
struct App {
    doc: Option<Document>,
    pending: Option<mpsc::Receiver<Result<Document, String>>>,
    error: String,
    nav: workspace::Navigation,
    jump: String,
    layout: workspace::LayoutState,
    prefs: shell::Prefs,
    commands: shell::Commands,
    assistant: assistant::Assistant,
}
impl App {
    fn load(&mut self, ctx: &Context, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        self.assistant.reset();
        self.pending = Some(rx);
        self.error.clear();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = Document::open(path);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn poll(&mut self, ctx: &Context) {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("Could not read the binary".into()),
            };
            self.pending = None;
            match result {
                Ok(mut doc) => {
                    doc.analysis.start(ctx, doc.data.clone());
                    ctx.send_viewport_cmd(ViewportCommand::Title(format!(
                        "{} — UDA",
                        doc.path.file_name().unwrap_or_default().to_string_lossy()
                    )));
                    self.assistant.reset();
                    self.nav = Default::default();
                    self.layout.opened(&doc);
                    self.jump.clear();
                    self.doc = Some(doc);
                }
                Err(e) => self.error = e,
            }
        }
    }
    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        use shell::Action;
        let palette = self.commands.open;
        let command = self.commands.input(
            &ctx,
            &mut self.prefs,
            self.layout.picker.is_some() || Popup::is_any_open(&ctx),
        );
        let modal = self.layout.picker.is_some() || self.commands.open || palette;
        let outer = ui.max_rect();
        let w = outer.width();
        let bottom = outer.bottom() - 23.;
        let mut open = command == Some(Action::Open);
        let mut action = None;
        if let Some(d) = &mut self.doc {
            d.analysis.bind(&d.book.bindings);
            d.analysis.poll(&ctx, &mut self.layout.log, &d.strings);
            if !d.reveal {
                d.viewport = model::Viewport {
                    selection: self.layout.selection.clone(),
                    offset: self.layout.offset,
                    token: self.layout.token.clone(),
                    cursor: self.layout.cursor,
                };
            }
            let free = !modal && !editing_text(&ctx) && !Popup::is_any_open(&ctx);
            match command {
                Some(Action::Assistant) => self.assistant.toggle(),
                Some(Action::NewTab) => d.duplicate(),
                Some(Action::CloseTab) => d.close_tab(d.active),
                Some(Action::NextTab) => d.activate((d.active + 1) % d.tabs.len()),
                Some(Action::PreviousTab) => {
                    d.activate((d.active + d.tabs.len() - 1) % d.tabs.len())
                }
                Some(Action::References) => self.layout.picker = Some(0),
                Some(Action::ToggleNav) => self.layout.hide_nav ^= true,
                Some(Action::ToggleInspector) => self.layout.hide_dock ^= true,
                Some(Action::MoveNav) => {
                    self.prefs.nav_right ^= true;
                    self.prefs.nav_float = false;
                    self.layout.hide_nav = false;
                }
                Some(Action::MoveInspector) => {
                    self.prefs.dock_top ^= true;
                    self.prefs.dock_float = false;
                    self.layout.hide_dock = false;
                }
                Some(Action::FloatNav) => {
                    self.prefs.nav_float ^= true;
                    self.layout.hide_nav = false;
                }
                Some(Action::FloatInspector) => {
                    self.prefs.dock_float ^= true;
                    self.layout.hide_dock = false;
                }
                Some(Action::Bytes) => {
                    self.layout.hide_bytes ^= true;
                    self.layout.selection = Default::default();
                }
                Some(Action::ResetLayout) => {
                    self.prefs.reset();
                    self.layout.hide_nav = false;
                    self.layout.hide_dock = false;
                    self.layout.hide_bytes = false;
                    ctx.data_mut(|data| {
                        for name in ["dock", "nav"] {
                            data.remove::<containers::panel::PanelState>(Id::new(name));
                        }
                    });
                }
                Some(Action::ResetShortcuts) => self.prefs.defaults(),
                _ => {}
            }
            if command.is_some() {
                ctx.request_repaint();
            }
            let escape = free
                && !self.layout.selection.active()
                && self.error.is_empty()
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));

            if let Some(p) = self.layout.reference_picker(&ctx, d) {
                action = Some(d.navigate(p));
            }
            if matches!(command, Some(Action::ToggleView | Action::Decompile)) {
                let address = if d.position.view == View::Pseudocode {
                    d.analysis
                        .code
                        .as_ref()
                        .and_then(|v| v.as_ref().ok())
                        .and_then(|c| c.calls.get(&self.layout.cursor?))
                        .map_or(d.position.address, |c| c.address)
                } else {
                    d.position.address
                };
                let target = Position {
                    address,
                    view: if d.position.view == View::Pseudocode {
                        View::Assembly
                    } else {
                        View::Pseudocode
                    },
                };
                action = Some(if d.back.last().is_some_and(|v| v.position == target) {
                    d.history(true)
                } else if d.forward.last().is_some_and(|v| v.position == target) {
                    d.history(false)
                } else {
                    d.navigate(target)
                });
                if action.as_ref().is_some_and(Result::is_ok) {
                    d.viewport.token.clone_from(&self.layout.token);
                }
            }
            fill(ui, rect(0., 0., w, 37.), BAR);
            let icon = |i: f32| rect(i, 5., 28., 26.);
            open |= tool(
                ui,
                icon(6.),
                ic::FOLDER_OPEN,
                GOLD,
                &format!("Open file   {MOD}O"),
            );
            for x in [39., 141., 217., 453.] {
                line(ui, x, 8., 1., 20.);
            }
            for (x, back, symbol, enabled) in [
                (46., true, ic::ARROW_LEFT, !d.back.is_empty()),
                (76., false, ic::ARROW_RIGHT, !d.forward.is_empty()),
            ] {
                if tool(
                    ui,
                    icon(x),
                    symbol,
                    if enabled { BLUE } else { rgb(0x73767a) },
                    if back {
                        "Back   Alt Left"
                    } else {
                        "Forward   Alt Right"
                    },
                ) || command == Some(if back { Action::Back } else { Action::Forward })
                    || (back && escape)
                    || (free
                        && ctx.input(|i| {
                            i.pointer.button_clicked(if back {
                                PointerButton::Extra1
                            } else {
                                PointerButton::Extra2
                            })
                        }))
                {
                    action = Some(d.history(back));
                }
            }
            if tool(ui, icon(106.), ic::CROSSHAIR, TEAL, "Go to entry point") {
                action = Some(
                    d.info()
                        .entry
                        .ok_or("No entry point".into())
                        .and_then(|address| {
                            d.navigate(Position {
                                address,
                                view: View::Assembly,
                            })
                        }),
                );
            }
            let strings = command == Some(Action::Strings);
            if strings {
                self.nav.open_strings();
            }
            let focus = strings
                || command == Some(Action::Find)
                || tool(
                    ui,
                    icon(149.),
                    ic::MAGNIFYING_GLASS,
                    TEXT,
                    &format!("Find in navigator   {MOD}F"),
                );
            if focus {
                self.layout.hide_nav = false;
            }
            if tool(
                ui,
                icon(180.),
                ic::BOOKMARK_SIMPLE,
                if d.marks.contains(&d.position.address) {
                    GOLD
                } else {
                    TEXT
                },
                &format!("Toggle bookmark   {MOD}B"),
            ) || command == Some(Action::Bookmark)
            {
                d.toggle();
            }
            let go = command == Some(Action::GoTo);
            let resp = field(
                ui,
                rect(228., 5., 214., 26.),
                "jump",
                &mut self.jump,
                "Go to address",
                go,
            );
            if resp.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter)) {
                action = Some(parse_va(&self.jump).and_then(|address| {
                    d.navigate(Position {
                        address,
                        view: if d.position.view == View::Pseudocode {
                            View::Assembly
                        } else {
                            d.position.view
                        },
                    })
                }));
                self.jump.clear();
            }
            if tool(
                ui,
                rect(460., 5., 27., 26.),
                ic::COMMAND,
                BLUE,
                "Commands and shortcuts   Shift+Cmd+P",
            ) {
                self.commands.show();
            }
            if tool(
                ui,
                icon(489.),
                ic::CHAT_CIRCLE_TEXT,
                if self.assistant.open { TEAL } else { TEXT },
                "OpenCode Go assistant",
            ) {
                self.assistant.toggle();
            }
            fit(
                ui,
                522.,
                18.,
                w - 743.,
                &d.path.file_name().unwrap_or_default().to_string_lossy(),
                13.,
                TEXT,
            );
            ui.interact(
                rect(522., 2., w - 748., 31.),
                ui.id().with("path"),
                Sense::hover(),
            )
            .on_hover_text(d.path.display().to_string());
            fit(
                ui,
                w - 210.,
                18.,
                126.,
                &format!("{}   /   {}", d.info().format, d.info().architecture),
                12.,
                DIM,
            );
            line(ui, w - 79., 8., 1., 20.);
            shell::handle(ui, icon(w - 70.), true, &mut self.prefs, &mut self.layout);
            shell::handle(ui, icon(w - 37.), false, &mut self.prefs, &mut self.layout);
            if let Some(p) = workspace::file_map(ui, d, w) {
                action = Some(d.navigate(p));
            }
            let mut body = child(ui, rect(0., 66., w, bottom - 66.), "workspace");
            if self.pending.is_none() {
                self.assistant.panel(&mut body, d, &mut self.layout);
            }
            self.layout.inspecting = self.assistant.inspecting();
            self.nav.inspecting.clone_from(&self.layout.inspecting);
            let remaining = body.available_width();
            if let Some(tab) = self.layout.requested_tab.take() {
                self.nav.select(tab);
                if remaining < 712. {
                    self.prefs.nav_float = true;
                }
            }
            if !self.layout.hide_dock && !self.prefs.dock_float {
                let pane = if self.prefs.dock_top {
                    TopBottomPanel::top("dock")
                } else {
                    TopBottomPanel::bottom("dock")
                };
                let result = pane
                    .resizable(true)
                    .default_height(if self.prefs.dock_height > 0. {
                        self.prefs.dock_height
                    } else {
                        112.
                    })
                    .height_range(66. ..=outer.height() * 0.4)
                    .frame(Frame::NONE.fill(SIDE))
                    .show_inside(&mut body, |ui| {
                        ui.set_min_height(ui.max_rect().height());
                        if let Some(p) = self.layout.dock(ui, d) {
                            action = Some(d.navigate(p));
                        }
                    });
                self.prefs.dock_height = result.response.rect.height();
            }
            if !self.layout.hide_nav && !self.prefs.nav_float && remaining >= 712. {
                let pane = if self.prefs.nav_right {
                    SidePanel::right("nav")
                } else {
                    SidePanel::left("nav")
                };
                let result = pane
                    .resizable(true)
                    .default_width(if self.prefs.nav_width > 0. {
                        self.prefs.nav_width
                    } else {
                        (w * 0.236).clamp(256., 368.)
                    })
                    .width_range(218. ..=remaining - 494.)
                    .frame(Frame::NONE.fill(SIDE))
                    .show_inside(&mut body, |ui| {
                        ui.set_min_width(ui.max_rect().width());
                        if let Some(p) = self.nav.render(ui, d, focus) {
                            if d.string_index(p.address).is_some() {
                                self.layout.show_refs();
                            }
                            action = Some(d.navigate(p));
                        }
                    });
                self.prefs.nav_width = result.response.rect.width();
            }
            if self.prefs.nav_float && !self.layout.hide_nav {
                shell::floating(
                    &ctx,
                    "Navigator",
                    &mut self.prefs.nav_rect,
                    [
                        (w - 364.).max(10.),
                        78.,
                        320.,
                        (bottom - 405.).clamp(180., 425.),
                    ],
                    &mut self.prefs.nav_float,
                    |ui| {
                        if let Some(p) = self.nav.render(ui, d, focus) {
                            if d.string_index(p.address).is_some() {
                                self.layout.show_refs();
                            }
                            action = Some(d.navigate(p));
                        }
                    },
                );
            }
            if self.prefs.dock_float && !self.layout.hide_dock {
                shell::floating(
                    &ctx,
                    "Inspector",
                    &mut self.prefs.dock_rect,
                    [(w - 624.).max(10.), (bottom - 265.).max(78.), 580., 182.],
                    &mut self.prefs.dock_float,
                    |ui| {
                        if let Some(p) = self.layout.dock(ui, d) {
                            action = Some(d.navigate(p));
                        }
                    },
                );
            }
            CentralPanel::default()
                .frame(Frame::NONE.fill(BG))
                .show_inside(&mut body, |ui| {
                    if let Some(p) = listing::render(ui, d, &mut self.layout) {
                        action = Some(d.navigate(p));
                    }
                });
            if std::mem::take(&mut self.layout.improve) {
                self.assistant.improve(d);
                ctx.request_repaint();
            }
            if let Some(q) = self.layout.selection.draft.take() {
                self.assistant.explain(q, self.layout.asking.take());
                ctx.request_repaint();
            }
            workspace::status(ui, d, w, bottom);
        } else {
            let center = outer.center();
            if self.pending.is_none() {
                open |= tool(
                    ui,
                    Rect::from_center_size(center, vec2(180., 34.)),
                    &format!("{}    Open file…   {MOD}O", ic::FOLDER_OPEN),
                    BLUE,
                    "Open a binary",
                );
                ui.painter().text(
                    center + vec2(0., 36.),
                    Align2::CENTER_CENTER,
                    "Or drop an ELF, PE or Mach-O file",
                    FontId::proportional(14.),
                    DIM,
                );
            } else {
                ui.painter().text(
                    center,
                    Align2::CENTER_CENTER,
                    "Reading binary…",
                    FontId::proportional(15.),
                    DIM,
                );
            }
        }
        if open && let Some(path) = rfd::FileDialog::new().pick_file() {
            self.load(&ctx, path);
        }
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
        {
            self.load(&ctx, path);
        }
        if let Some(result) = action {
            self.error = result.err().unwrap_or_default();
            if !self.error.is_empty() {
                self.layout.log.push(self.error.clone());
            }
            ctx.request_repaint();
        }
        if self.pending.is_some() {
            fill(ui, rect(0., bottom, w, 23.), BAR);
            label(ui, 10., bottom + 11., "Reading binary…", 13., TEXT);
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        if !self.error.is_empty() {
            fill(ui, rect(0., bottom, w, 23.), rgb(0x522c2c));
            fit(ui, 10., bottom + 11., w - 42., &self.error, 13., TEXT);
            if tool(ui, rect(w - 31., bottom, 28., 23.), ic::X, TEXT, "Dismiss")
                || ctx.input(|i| i.key_pressed(Key::Escape))
            {
                self.error.clear();
            }
        }
    }
}
impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Err(e) = self.prefs.save(&self.layout) {
            eprintln!("Could not save workspace: {e}");
        }
    }
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        CentralPanel::default()
            .frame(Frame::NONE.fill(BG))
            .show(ctx, |ui| self.draw(ui));
    }
}

#[cfg(all(test, any(target_arch = "aarch64", target_arch = "x86_64")))]
mod desktop_tests;
