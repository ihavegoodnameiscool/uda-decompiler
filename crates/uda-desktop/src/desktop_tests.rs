use super::*;
use eframe::egui;
use egui::containers::panel::PanelState;
struct Window {
    app: App,
    ctx: Context,
    size: Vec2,
    copied: Option<String>,
}
impl Window {
    fn new() -> Self {
        let mut app = App::default();
        let doc = Document::open(std::env::current_exe().unwrap()).unwrap();
        app.layout.opened(&doc);
        app.doc = Some(doc);
        let ctx = Context::default();
        setup(&ctx);
        let mut window = Self {
            app,
            ctx,
            size: vec2(1360., 860.),
            copied: None,
        };
        window.frame(vec![]);
        window.frame(vec![]);
        window
    }
    fn frame(&mut self, events: Vec<Event>) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let output = self.ctx.run(raw, |ctx| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| self.app.draw(ui));
        });
        for cmd in output.platform_output.commands {
            if let OutputCommand::CopyText(text) = cmd {
                self.copied = Some(text);
            }
        }
    }
    fn pointer(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    fn click(&mut self, x: f32, y: f32) {
        self.pointer(pos2(x, y), true);
        self.pointer(pos2(x, y), false);
        self.frame(vec![]);
    }
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.pointer(from, true);
        self.frame(vec![Event::PointerMoved(to)]);
        self.frame(vec![]);
        self.pointer(to, false);
        self.frame(vec![]);
    }
    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }
    fn doc(&self) -> &Document {
        self.app.doc.as_ref().unwrap()
    }
    fn panel(&self, id: &str) -> Rect {
        PanelState::load(&self.ctx, Id::new(id)).unwrap().rect
    }
}

#[test]
fn navigate_select_and_bookmark() {
    let mut w = Window::new();
    let start = w.doc().position;
    let next = w.doc().listing.as_ref().unwrap().instructions[1].address;
    w.key(Key::ArrowDown);
    assert_eq!(w.doc().position.address, next);
    w.key(Key::ArrowUp);
    assert_eq!(w.doc().position, start);
    let row = if w.doc().name(start.address).is_some() {
        140.
    } else {
        122.
    };
    w.click(620., row);
    assert_eq!(w.doc().position.address, next);
    w.click(w.panel("nav").right() + 182., 81.);
    assert_eq!(
        w.doc().position,
        Position {
            address: next,
            view: View::Hex
        }
    );
    w.click(194., 17.);
    assert!(w.doc().marks.contains(&next));
    w.click(265., 80.);
    w.click(66., 165.);
    assert_eq!(
        w.doc().position,
        Position {
            address: next,
            view: View::Assembly
        }
    );
    w.click(58., 18.);
    assert_eq!(w.doc().position.view, View::Hex);
    w.click(119., 18.);
    assert_eq!(w.doc().position, start);
    w.click(295., 17.);
    w.frame(vec![Event::Text(format!("{next:X}"))]);
    w.key(Key::Enter);
    assert_eq!(w.doc().position.address, next);
}

#[test]
fn resize_collapse_and_reopen() {
    let mut w = Window::new();
    let sidebar = w.panel("nav");
    assert!(sidebar.width() > 300.);
    w.drag(pos2(sidebar.right(), 320.), pos2(420., 320.));
    assert!(w.panel("nav").width() > 400.);
    w.drag(pos2(535., w.panel("dock").top()), pos2(535., 620.));
    assert!(w.panel("dock").height() > 200.);
    w.click(1302., 17.);
    w.click(1336., 17.);
    assert!(w.app.layout.hide_nav && w.app.layout.hide_dock);
    w.size = vec2(840., 540.);
    w.frame(vec![]);
    w.click(785., 17.);
    w.click(817., 17.);
    assert!(!w.app.layout.hide_nav && !w.app.layout.hide_dock);
    assert!(w.panel("nav").width() <= 346.);
    assert!(w.panel("dock").height() <= 216.);
}

#[test]
fn file_map_and_replacement() {
    let mut w = Window::new();
    let info = w.doc().info();
    let s = info
        .sections
        .iter()
        .filter(|s| s.file_offset.is_some() && !s.code)
        .max_by_key(|s| s.file_size.min(s.size))
        .unwrap();
    let fraction = (s.file_offset.unwrap() + s.file_size.min(s.size) / 2) as f64 / info.size as f64;
    let address = s.address;
    w.click(9. + 1126. * fraction as f32, 51.);
    assert_eq!(
        w.doc().position,
        Position {
            address,
            view: View::Assembly
        }
    );
    w.click(194., 17.);
    let (tx, rx) = mpsc::channel();
    w.app.pending = Some(rx);
    tx.send(Err("read failure".into())).unwrap();
    w.app.poll(&w.ctx);
    assert!(w.doc().marks.contains(&address));
    let (tx, rx) = mpsc::channel();
    w.app.pending = Some(rx);
    tx.send(Document::open(std::env::current_exe().unwrap()))
        .unwrap();
    w.app.poll(&w.ctx);
    assert!(w.doc().marks.is_empty() && w.doc().back.is_empty());
}

#[test]
fn strings_shortcut_filter_jump_and_back() {
    let mut w = Window::new();
    let start = w.doc().position;
    let needle = std::hint::black_box("UDA_StringJumpFixture42");
    let found = w
        .doc()
        .strings
        .iter()
        .find(|s| s.text.contains(needle))
        .expect("fixture in data section");
    let expected = found.address;
    w.app.layout.hide_nav = true;
    w.frame(vec![Event::Key {
        key: Key::F12,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::SHIFT,
    }]);
    assert!(!w.app.layout.hide_nav);
    w.key(Key::X);
    assert!(
        w.app.layout.picker.is_none(),
        "X belongs to the filter while editing"
    );
    w.frame(vec![Event::Text(needle.to_ascii_lowercase())]);
    w.key(Key::Enter);
    assert_eq!(
        w.doc().position,
        Position {
            address: expected,
            view: View::Assembly
        }
    );
    // The dock is already showing References. X must still open the chooser.
    w.key(Key::X);
    assert_eq!(w.app.layout.picker, Some(0));
    w.key(Key::Enter);
    w.key(Key::F5);
    assert_eq!(w.app.layout.picker, Some(0));
    assert!(w.app.error.is_empty());
    w.key(Key::Escape);
    assert!(w.app.layout.picker.is_none());
    assert_eq!(w.doc().position.address, expected);
    w.click(w.panel("nav").right() + 304., 80.);
    assert_eq!(w.app.layout.picker, Some(0));
    w.key(Key::Escape);
    w.click(58., 18.);
    assert_eq!(w.doc().position, start);
    w.click(64., 164.);
    assert_eq!(
        w.doc().position,
        Position {
            address: expected,
            view: View::Assembly
        }
    );
}

#[cfg(target_os = "macos")]
#[test]
fn background_function_and_string_navigation() {
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let object = dir.path().join("messages.o");
    let file = dir.path().join("messages.dylib");
    assert!(
        Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-type=lib",
                "--emit=obj",
                "-Cpanic=abort",
                "-Copt-level=2",
                "tests/fixtures/messages.rs",
                "-o"
            ])
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("cc")
            .arg("-dynamiclib")
            .arg(object)
            .arg("-o")
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );

    let mut w = Window::new();
    w.app.load(&w.ctx, file);
    let wait = |w: &mut Window, ready: fn(&Document) -> bool| {
        let start = Instant::now();
        loop {
            w.app.poll(&w.ctx);
            w.frame(vec![]);
            if w.app.pending.is_none() && ready(w.doc()) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{} {}",
                w.app.error,
                w.doc().analysis.status
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        w.frame(vec![]);
    };
    wait(&mut w, |d| d.analysis.finished);
    let addr = |name: &str| {
        w.doc()
            .analysis
            .functions
            .iter()
            .find(|f| f.short == name)
            .unwrap()
            .address
    };
    let report = addr("report_identity");
    let config = addr("config_total");
    let caller = addr("parse_config");
    verify_reconstruction(w.doc(), config, caller, dir.path());
    let m = w.doc().analysis.map.as_ref().expect("map complete");
    assert!(m.row(config).is_some());
    let path = dir.path().join("cached-map.json");
    m.save(&path).unwrap();
    let cached = semantic::Map::read(&path).unwrap();
    assert_eq!(cached.counts, m.counts);
    assert_eq!(cached.edges, m.edges);
    assert!(cached.edges.contains_key(&(1, 0)), "{:?}", cached.edges);
    let mut related = semantic::Search::related(w.doc(), addr("greeting"), 0);
    while !related.poll(w.doc()) {}
    assert!(
        related
            .hits
            .iter()
            .any(|&(_, a)| a == addr("select_message")),
        "{:?}",
        related.results(w.doc())
    );
    assert_eq!(cached.rows.len(), m.rows.len());
    for (q, expected) in [
        ("Where is configuration parsed?", caller),
        ("current identity", report),
        ("unexplored", config),
    ] {
        let mut task = semantic::Search::new(q.into(), 0);
        while !task.poll(w.doc()) {}
        assert!(
            task.hits.iter().any(|&(_, a)| a == expected),
            "{q}: {:?}",
            task.results(w.doc())
        );
    }

    let (greeting, twice, increment) = (addr("greeting"), addr("twice"), addr("increment"));
    let string = w
        .doc()
        .strings
        .iter()
        .find(|s| s.text == "Welcome to UDA!")
        .unwrap()
        .address;
    let site = w
        .doc()
        .analysis
        .incoming(string)
        .iter()
        .find(|l| l.function == greeting)
        .unwrap()
        .from;
    assert!(
        w.doc()
            .analysis
            .incoming(increment)
            .iter()
            .any(|l| l.function == twice)
    );
    w.click(194., 80.);
    w.click(86., 114.);
    w.frame(vec![Event::Text("Welcome".into())]);
    w.key(Key::Enter);
    assert_eq!(
        w.doc().position,
        Position {
            address: string,
            view: View::Assembly
        }
    );
    assert!(w.doc().listing.is_none());
    w.frame(vec![]);
    let right = w.panel("nav").right();
    w.click(right + 180., 80.);
    assert_eq!(
        w.doc().position,
        Position {
            address: string,
            view: View::Hex
        }
    );
    w.click(right + 55., 80.);
    assert_eq!(
        w.doc().position,
        Position {
            address: string,
            view: View::Assembly
        }
    );
    let row = w
        .doc()
        .analysis
        .incoming(string)
        .iter()
        .position(|s| s.from == site)
        .unwrap();
    w.click(87., w.panel("dock").top() + 39. + 19. * row as f32);
    assert_eq!(w.doc().position.address, site);
    w.click(58., 18.);
    assert_eq!(w.doc().position.address, string);
    w.key(Key::X);
    assert_eq!(w.app.layout.picker, Some(0));
    for _ in 0..row {
        w.key(Key::ArrowDown);
    }
    assert_eq!(w.app.layout.picker, Some(row));
    assert_eq!(w.doc().position.address, string);
    w.key(Key::F5);
    assert!(w.app.layout.picker.is_none());
    assert_eq!(
        w.doc().position,
        Position {
            address: site,
            view: View::Pseudocode
        }
    );
    wait(&mut w, |d| d.analysis.code.is_some());
    assert_eq!(
        w.doc()
            .analysis
            .code
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .entry,
        greeting
    );
    w.click(58., 18.);
    // Open the same chooser from the dock and use the mouse to decompile.
    w.click(360., w.panel("dock").top() + 12.);
    w.frame(vec![]);
    assert_eq!(w.app.layout.picker, Some(0));
    w.click(680., 404. + row as f32 * 24.);
    assert_eq!(w.app.layout.picker, Some(row));
    w.click(874., 509.);
    assert!(w.app.layout.picker.is_none());
    assert_eq!(
        w.doc().position,
        Position {
            address: site,
            view: View::Pseudocode
        }
    );
    w.click(58., 18.);
    w.key(Key::X);
    for _ in 0..row {
        w.key(Key::ArrowDown);
    }
    w.key(Key::Enter);
    assert!(w.app.layout.picker.is_none());
    assert_eq!(
        w.doc().position,
        Position {
            address: site,
            view: View::Assembly
        }
    );
    w.key(Key::F5);
    wait(&mut w, |d| d.analysis.code.is_some());
    assert_eq!(
        w.doc()
            .analysis
            .code
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .entry,
        greeting
    );
    w.key(Key::F5);
    assert_eq!(
        w.doc().position,
        Position {
            address: site,
            view: View::Assembly
        }
    );

    w.click(36., 80.);
    w.click(86., 114.);
    w.frame(vec![Event::Text("twice".into())]);
    w.key(Key::Enter);
    assert_eq!(w.doc().position.address, twice);
    w.key(Key::F5);
    wait(&mut w, |d| d.analysis.code.is_some());
    let code = w.doc().analysis.code.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(code.entry, twice);
    // Exercise the same open analysis session the agent uses, including
    // reverse edges and parallel decompilation without moving the UI.
    for kind in [
        "trace_path",
        "cfg",
        "ssa",
        "instructions",
        "types",
        "arguments",
        "memory_refs",
        "callees",
        "callers",
        "compare_functions",
    ] {
        let targets = match kind {
            "compare_functions" | "trace_path" => vec![twice, increment],
            "callers" => vec![increment],
            _ => vec![twice],
        };
        let ticket = w.doc().analysis.inspect(kind, targets, 0).unwrap();
        let v = ticket.rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(v[0]["result"].is_object(), "{kind} {v}");
        if kind == "compare_functions" {
            assert!(v[1]["result"].is_object());
        }
        if matches!(kind, "callers" | "callees") {
            assert!(
                v[0]["result"]["edges"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["from"] == format!("{twice:#x}")
                        && e["target"] == format!("{increment:#x}")),
                "{v}"
            );
        }
    }
    assert_eq!(w.doc().position.address, twice);
    let mut book = crate::notebook::Book::at(dir.path().join("notes.json"));
    for (address, kind, subject, text) in [
        (twice, "function", "", "double_value"),
        (increment, "function", "", "add_one"),
        (twice, "variable", "arg1", "value"),
        (twice, "comment", "", "user note"),
    ] {
        book.put(crate::notebook::Note {
            address,
            kind: kind.into(),
            subject: subject.into(),
            text: text.into(),
            confirmed: false,
            evidence: vec![],
        })
        .unwrap();
    }
    let annotated = book.view(code);
    assert!(
        annotated.lines[0].contains("double_value("),
        "{:?}",
        annotated.lines
    );
    assert!(
        annotated.lines.iter().any(|l| l.contains("add_one(")),
        "{:?}",
        annotated.lines
    );
    assert!(annotated.lines[0].contains("user note"));
    if crate::pseudocode::has_variable(code, "arg1") {
        assert!(crate::pseudocode::has_variable(&annotated, "value"));
    }
    assert_eq!(code.calls.len(), annotated.calls.len());
    assert!(!code.lines[0].contains("user note"));
    let line = *code
        .calls
        .iter()
        .find(|(_, s)| s.target == Some(increment))
        .unwrap()
        .0;
    wait(&mut w, |d| {
        d.analysis
            .preview(
                d.analysis
                    .functions
                    .iter()
                    .find(|f| f.short == "increment")
                    .unwrap()
                    .address,
            )
            .is_some()
    });
    w.click(right + 175., 134. + line as f32 * 20.);
    wait(&mut w, |d| d.analysis.code.is_some());
    assert_eq!(
        w.doc().position,
        Position {
            address: increment,
            view: View::Pseudocode
        }
    );
    w.click(58., 18.);
    wait(&mut w, |d| d.analysis.code.is_some());
    assert_eq!(
        w.doc().position,
        Position {
            address: twice,
            view: View::Pseudocode
        }
    );

    w.app
        .doc
        .as_mut()
        .unwrap()
        .navigate(Position {
            address: report,
            view: View::Pseudocode,
        })
        .unwrap();
    wait(&mut w, |d| d.analysis.code.is_some());
    let code = w.doc().analysis.code.as_ref().unwrap().as_ref().unwrap();
    let (line, _) = code
        .calls
        .iter()
        .find(|(i, _)| code.lines[**i].contains(r#"(0, "Current identity is %d")"#))
        .unwrap();
    let text = &code.lines[*line];
    let start = text.find('"').unwrap();
    let offset = w.ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text[..start].to_string(), FontId::monospace(13.5), TEXT)
            .size()
            .x
    });
    let target = code.literals[line][0].1;
    let y = 134. + *line as f32 * 20.;
    let full = code.lines.join("\n");
    w.frame(vec![Event::Copy]);
    assert_eq!(w.copied.take().as_ref(), Some(&full));
    w.frame(vec![Event::Key {
        key: Key::C,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    assert_eq!(w.copied.take().as_ref(), Some(&full));
    w.click(w.size.x - 52., 110.);
    assert_eq!(w.copied.take().as_ref(), Some(&full));
    let x = right + 62.;
    let measure = |w: &Window, s: &str| {
        w.ctx.fonts_mut(|f| {
            f.layout_no_wrap(s.to_owned(), FontId::monospace(13.5), TEXT)
                .size()
                .x
        })
    };
    let first = x + offset + measure(&w, "\"");
    let last = first + measure(&w, "Current identity");
    w.drag(pos2(first, y), pos2(last, y));
    assert_eq!(w.doc().position.view, View::Pseudocode);
    w.frame(vec![Event::Copy]);
    assert_eq!(w.copied.take().as_deref(), Some("Current identity"));
    w.click(w.size.x - 52., 110.);
    assert_eq!(w.copied.take().as_deref(), Some("Current identity"));
    w.drag(pos2(w.size.x - 36., 154.), pos2(x, 134.));
    w.frame(vec![Event::Copy]);
    let two_lines = full.lines().take(2).collect::<Vec<_>>().join("\n");
    assert_eq!(w.copied.take(), Some(two_lines));
    w.frame(vec![Event::Key {
        key: Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    w.frame(vec![Event::Copy]);
    assert_eq!(w.copied.take().as_ref(), Some(&full));
    w.key(Key::Escape);
    assert!(!w.app.layout.selection.active());
    w.click(right + 62. + offset + 22., y);
    assert_eq!(
        w.doc().position,
        Position {
            address: target,
            view: View::Assembly
        }
    );
    assert_eq!(
        w.doc().strings[w.doc().string_index(target).unwrap()].text,
        "Current identity is %d"
    );
    let section = w.doc().section(target).unwrap();
    let data_x = right + (section.name.chars().count() + 18) as f32 * 7.8 + 25. + 216.;
    let data_y = 95.
        + 19.
            * (w.doc()
                .strings
                .iter()
                .filter(|s| s.address >= section.address && s.address < target)
                .count() as f32
                + 0.5);
    let start = data_x + measure(&w, "\"");
    let end = start + measure(&w, "Current");
    w.drag(pos2(start, data_y), pos2(end, data_y));
    w.frame(vec![Event::Copy]);
    assert_eq!(w.copied.take().as_deref(), Some("Current"));
}

#[test]
fn select_copy_disassembly_and_hex() {
    let mut w = Window::new();
    let right = w.panel("nav").right();
    let address = w.doc().position.address;
    let line = if w.doc().name(address).is_some() {
        122.
    } else {
        104.
    };
    w.drag(pos2(right + 26., line), pos2(right + 164., line));
    w.frame(vec![Event::Copy]);
    assert_eq!(w.copied.take(), Some(format!("{address:016X}")));
    w.click(right + 180., 80.);
    assert!(!w.app.layout.selection.active());
    let section = w.doc().section(address).unwrap();
    let base = section.address;
    w.drag(pos2(right + 18., 127.), pos2(right + 155., 127.));
    w.frame(vec![Event::Copy]);
    let text = w.copied.take().unwrap();
    let copied = u64::from_str_radix(&text, 16).unwrap();
    assert_eq!(text.len(), 16);
    assert!(copied >= base && copied <= address);
}

impl Window {
    fn shortcut(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                modifiers,
                pressed,
                physical_key: None,
                repeat: false,
            }]);
        }
    }
}
#[test]
fn independent_tabs_and_history() {
    let mut w = Window::new();
    let start = w.doc().position;
    w.shortcut(Key::T, Modifiers::COMMAND);
    assert_eq!(w.doc().tabs.len(), 2);
    assert_eq!(w.doc().active, 1);
    w.key(Key::Tab);
    assert_eq!(w.doc().position.view, View::Pseudocode);
    w.shortcut(Key::Tab, Modifiers::CTRL);
    assert_eq!(w.doc().position, start);
    assert!(w.doc().back.is_empty());
    w.shortcut(Key::Tab, Modifiers::CTRL);
    assert_eq!(w.doc().position.view, View::Pseudocode);
    w.key(Key::Escape);
    assert_eq!(w.doc().position, start);
    assert_eq!(w.doc().forward.len(), 1);
    w.shortcut(Key::W, Modifiers::COMMAND);
    assert_eq!(w.doc().tabs.len(), 1);
    assert!(w.doc().forward.is_empty());
}

#[test]
fn panel_commands_and_palette() {
    let mut w = Window::new();
    for (query, right) in [("move navigator", true), ("move navigator", false)] {
        w.shortcut(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
        w.frame(vec![]);
        assert!(w.app.commands.open);
        w.frame(vec![Event::Text(query.into())]);
        w.key(Key::Enter);
        w.frame(vec![]);
        assert!(!w.app.commands.open);
        assert_eq!(w.app.prefs.nav_right, right);
        assert_eq!(w.panel("nav").left() > 650., right);
    }
    let handle = pos2(1304., 18.);
    w.drag(handle, pos2(1310., 410.));
    assert!(w.app.prefs.nav_right);
    w.drag(handle, pos2(680., 410.));
    assert!(w.app.prefs.nav_float);
    w.app.prefs.dock_float = true;
    w.size = vec2(840., 540.);
    for _ in 0..4 {
        w.frame(vec![]);
    }
    assert!(w.app.prefs.nav_rect.unwrap()[2] > 200.);
    assert!(w.app.prefs.dock_rect.unwrap()[2] > 400.);
    let serialized = serde_json::to_vec(&w.app.prefs).unwrap();
    assert_eq!(
        serde_json::from_slice::<shell::Prefs>(&serialized).unwrap(),
        w.app.prefs
    );
}
#[test]
fn history_restores_listing_scroll_and_selection() {
    let mut w = Window::new();
    let addr = w.doc().position.address;
    let page = w.doc().listing.as_ref().unwrap().clone();
    w.drag(pos2(356., 123.), pos2(435., 123.));
    assert!(w.app.layout.selection.active());
    w.frame(vec![
        Event::PointerMoved(pos2(740., 280.)),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -7.),
            modifiers: Modifiers::NONE,
        },
    ]);
    for _ in 0..10 {
        w.frame(vec![]);
    }
    let scroll = w.app.layout.offset.unwrap();
    assert!(scroll.y > 0.);
    w.click(w.panel("nav").right() + 170., 80.);
    w.click(56., 17.);
    assert_eq!(w.doc().position.address, addr);
    assert!(w.app.layout.selection.active());
    assert!((w.app.layout.offset.unwrap().y - scroll.y).abs() < 1.);
    assert!(std::sync::Arc::ptr_eq(
        w.doc().listing.as_ref().unwrap(),
        &page
    ));
}

#[test]
#[ignore = "requires UDA_TIMING_IMAGE and UDA_TIMING_ADDRESS"]
fn interactive_frames() {
    use std::time::{Duration, Instant};
    let mut w = Window::new();
    let mut doc = Document::open(std::env::var_os("UDA_TIMING_IMAGE").unwrap().into()).unwrap();
    let address = u64::from_str_radix(&std::env::var("UDA_TIMING_ADDRESS").unwrap(), 16).unwrap();
    doc.navigate(Position {
        address,
        view: View::Assembly,
    })
    .unwrap();
    w.app.layout.opened(&doc);
    doc.analysis.start(&w.ctx, doc.data.clone());
    w.app.doc = Some(doc);
    let start = Instant::now();
    w.key(Key::F5);
    while w.doc().analysis.code.is_none() {
        assert!(start.elapsed() < Duration::from_secs(30));
        w.frame(vec![]);
        std::thread::sleep(Duration::from_millis(4));
    }
    println!(
        "First F5 response {:?} with {} names",
        start.elapsed(),
        w.doc().analysis.functions.len()
    );
    let code = w
        .doc()
        .analysis
        .code
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(code.entry, address);
    let mut times = vec![];
    for _ in 0..120 {
        let start = Instant::now();
        w.key(Key::Tab);
        w.key(Key::Tab);
        times.push(start.elapsed().as_micros());
        assert!(std::sync::Arc::ptr_eq(
            &code,
            w.doc().analysis.code.as_ref().unwrap().as_ref().unwrap()
        ));
    }
    times.sort();
    println!(
        "120 cached round trips including four frames each, median {} us p95 {} us",
        times[60], times[113]
    );
    w.key(Key::Tab);
    let mut frames = vec![];
    for _ in 0..240 {
        let start = Instant::now();
        w.frame(vec![
            Event::PointerMoved(pos2(740., 280.)),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -10.),
                modifiers: Modifiers::NONE,
            },
        ]);
        frames.push(start.elapsed().as_micros());
    }
    frames.sort();
    println!(
        "240 scroll frames, median {} us p95 {} us with {} functions",
        frames[120],
        frames[227],
        w.doc().analysis.functions.len()
    );
    w.shortcut(Key::F, Modifiers::COMMAND);
    let start = Instant::now();
    let expected = w
        .doc()
        .analysis
        .functions
        .iter()
        .rev()
        .find(|f| f.full.starts_with("sub_") && f.address != address)
        .unwrap();
    let (query, dest) = (expected.full.clone(), expected.address);
    w.frame(vec![Event::Text(query)]);
    w.key(Key::Enter);
    while w.app.nav.searching() {
        w.frame(vec![]);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    assert_eq!(w.doc().position.address, dest);
    println!("Navigator search {:?}", start.elapsed());
}

#[test]
fn remap_shortcut_and_navigate_with_mouse_buttons() {
    let mut w = Window::new();
    w.shortcut(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
    w.frame(vec![]);
    w.click(837., 322.);
    // An existing binding must not replace the new-tab shortcut.
    w.key(Key::F5);
    w.key(Key::F8);
    w.key(Key::Escape);
    w.frame(vec![]);
    assert!(!w.app.commands.open);
    w.shortcut(Key::T, Modifiers::COMMAND);
    assert_eq!(w.doc().tabs.len(), 1);
    w.key(Key::F8);
    assert_eq!(w.doc().tabs.len(), 2);
    let start = w.doc().position;
    w.key(Key::F5);
    assert_eq!(w.doc().position.view, View::Pseudocode);
    for (button, view) in [
        (PointerButton::Extra1, start.view),
        (PointerButton::Extra2, View::Pseudocode),
    ] {
        for pressed in [true, false] {
            w.frame(vec![Event::PointerButton {
                pos: pos2(640., 305.),
                button,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        assert_eq!(w.doc().position.view, view);
    }
}

#[test]
fn assistant_shortcut_and_selected_text_stay_local() {
    let mut w = Window::new();
    w.shortcut(Key::A, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(w.app.assistant.open);
    w.size = vec2(840., 540.);
    w.frame(vec![]);
    w.shortcut(Key::A, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(!w.app.assistant.open);
    w.size = vec2(1360., 860.);
    w.frame(vec![]);
    w.drag(pos2(356., 123.), pos2(435., 123.));
    assert!(w.app.layout.selection.active());
    w.app.layout.selection.ask = true;
    w.frame(vec![]);
    assert!(w.app.assistant.open);
    assert!(w.copied.is_none());
}

#[cfg(target_os = "macos")]
fn verify_reconstruction(d: &Document, config: u64, caller: u64, path: &std::path::Path) {
    use uda_analysis::reconstruction::*;
    let session = uda_analysis::Session::new(d.data.borrow_dependent()).unwrap();
    let report = session.decompile(config).unwrap();
    let inputs = report.input_evidence();
    let input = &inputs[0];
    let mut b = Binding {
        variants: vec![],
        register: input.register.clone(),
        name: "settings".into(),
        ty: "Preferences".into(),
        fields: vec![
            Member {
                offset: 4,
                size: 4,
                name: "count".into(),
                ty: "u32".into(),
            },
            Member {
                offset: 8,
                size: 8,
                name: "total".into(),
                ty: "u64".into(),
            },
        ],
    };
    assert!(
        b.validate(input).is_ok(),
        "{inputs:?} {}",
        report.pseudocode
    );
    let ticket = d
        .analysis
        .enqueue("review_input", vec![config], 0, Some(b.clone()))
        .unwrap();
    let reply = ticket
        .rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    let value = &reply[0]["result"];
    assert!(value["edits"].is_array(), "{reply} {}", report.pseudocode);
    let mut book = crate::notebook::Book::at(path.join("recovery.json"));
    book.stage = Some((config, value.clone()));
    book.apply().unwrap();
    let view = session
        .reviewed_listing(&report, &book.bindings, &inputs)
        .unwrap();
    assert!(
        view.contains("Preferences *settings")
            && view.contains("settings->total")
            && view.contains("settings->count"),
        "{view}"
    );
    let call = session.decompile(caller).unwrap();
    let view = session.reviewed_listing(&call, &book.bindings, &call.input_evidence());
    assert!(
        view.as_deref().is_some_and(
            |s| s.contains("config_total(settings)") && !s.contains("settings: settings")
        ),
        "{view:?} {}",
        call.pseudocode
    );
    b.fields[0].offset = 0;
    assert!(b.validate(input).is_err());
    book.revert().unwrap();
    assert!(book.bindings.is_empty());
}
