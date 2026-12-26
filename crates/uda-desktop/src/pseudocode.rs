use super::{model::*, paint::*};
use eframe::egui::*;

// Scan quoted strings first. Escaped quotes and comment markers within a
// format string must not consume the call annotation that follows it.
fn literal_prefix(s: &str) -> Option<&str> {
    let body = s.strip_prefix('"').or_else(|| s.strip_prefix("u\""))?;
    let mut escape = false;
    for (i, byte) in body.bytes().enumerate() {
        if escape {
            escape = false;
        } else if byte == b'\\' {
            escape = true;
        } else if byte == b'"' {
            return Some(&s[..s.len() - body.len() + i + 1]);
        }
    }
    None
}

#[derive(Clone)]
pub struct Span {
    end: usize,
    color: Color32,
    variable: bool,
}
pub fn highlight(line: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        if rest.starts_with("/*") {
            spans.push(Span {
                end: line.len(),
                color: FAINT,
                variable: false,
            });
            break;
        }
        if let Some(t) = literal_prefix(rest) {
            rest = &rest[t.len()..];
            spans.push(Span {
                end: line.len() - rest.len(),
                color: rgb(0xffad57),
                variable: false,
            });
            continue;
        }
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let is_word = word(rest.chars().next().unwrap());
        let n = rest
            .char_indices()
            .skip(1)
            .find(|&(i, c)| word(c) != is_word || c == '"' || rest[i..].starts_with("/*"))
            .map_or(rest.len(), |(i, _)| i);
        let (t, next) = rest.split_at(n);
        let color = if !is_word {
            DIM
        } else if matches!(
            t,
            "if" | "else"
                | "while"
                | "return"
                | "void"
                | "noreturn"
                | "break"
                | "do"
                | "goto"
                | "let"
                | "switch"
                | "case"
                | "default"
        ) {
            BLUE
        } else if t.starts_with("bits")
            || matches!(
                t,
                "bool" | "ptr" | "u64" | "i64" | "u32" | "i32" | "u8" | "i8"
            )
        {
            TEAL
        } else if t.starts_with(|c: char| c.is_ascii_digit()) {
            NUMBER
        } else if next.starts_with('(') {
            GOLD
        } else {
            TEXT
        };
        spans.push(Span {
            end: line.len() - next.len(),
            color,
            variable: color == TEXT,
        });
        rest = next;
    }
    spans
}

/// Reuse the listing palette while preserving the original snippet for selection.
pub fn snippet(code: &str) -> text::LayoutJob {
    let mut job = text::LayoutJob::default();
    for line in code.split_inclusive('\n') {
        let mut start = 0;
        for span in highlight(line) {
            job.append(
                &line[start..span.end],
                0.,
                TextFormat {
                    font_id: FontId::monospace(13.),
                    color: span.color,
                    line_height: Some(19.),
                    ..Default::default()
                },
            );
            start = span.end;
        }
    }
    job
}

fn tokens(
    ui: &Ui,
    mut x: f32,
    y: f32,
    code: &crate::analysis::Code,
    i: usize,
    selected: &mut String,
    d: &Document,
) -> (Option<u64>, bool) {
    let mut over_variable = false;
    let line = &code.lines[i];
    let mut strings = code.literals.get(&i).into_iter().flatten().peekable();
    let mut start = 0;
    let mut jump = None;
    for span in &code.spans[i] {
        let t = &line[start..span.end];
        start = span.end;
        let right = mono(
            ui,
            x,
            y,
            t,
            if span.color == FAINT { 13. } else { 13.5 },
            span.color,
        );
        let hit = rect(x, y - 10., right - x, 20.);
        if span.variable && t == selected.as_str() {
            fill(ui, hit, Color32::from_rgba_unmultiplied(96, 180, 255, 55));
        }
        let literal = strings.next_if(|(text, _)| text == t).map(|v| v.1);
        let address = literal.or_else(|| {
            t.strip_prefix("0x")
                .or_else(|| t.strip_prefix("sub_"))
                .and_then(|v| u64::from_str_radix(v, 16).ok())
                .filter(|&a| d.section(a).is_some())
        });
        if let Some(a) = address {
            let resp = ui
                .interact(hit, ui.id().with(("target", i, start)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_ui(|ui| super::shell::preview(ui, d, a, &d.describe(a)));
            if resp.hovered() {
                fill(ui, rect(x, y + 8., right - x, 1.), GOLD);
            }
            if resp.clicked() {
                jump = Some(a);
            }
        } else if span.variable && ui.rect_contains_pointer(hit) {
            over_variable = true;
            if ui.input(|p| p.pointer.primary_clicked()) {
                selected.clear();
                selected.push_str(t);
                ui.ctx().request_repaint();
            }
            ui.interact(hit, ui.id().with(("variable", i, start)), Sense::hover())
                .on_hover_ui(|ui| {
                    ui.colored_label(TEAL, t);
                    let mut n = 0;
                    for (row, spans) in code.spans.iter().enumerate() {
                        let mut first = 0;
                        if spans.iter().any(|v| {
                            let token = &code.lines[row][first..v.end];
                            first = v.end;
                            v.variable && token == t
                        }) {
                            n += 1;
                            if n <= 4 {
                                ui.monospace(format!(
                                    "{:>4}   {}",
                                    row + 1,
                                    code.lines[row].trim().chars().take(76).collect::<String>()
                                ));
                            }
                        }
                    }
                    ui.small(format!("{n} matching lines"));
                });
        }
        x = right;
    }
    (jump, over_variable)
}

#[test]
fn quoted_text_preserves_embedded_comments_and_escapes() {
    let literal = r#"u"hello \"/* */\" \\ %d""#;
    let line = format!("{literal}); /* 0x1234 */");
    assert_eq!(literal_prefix(&line), Some(literal));
    assert_eq!(literal_prefix("/* comment */"), None);
}

pub fn render(
    ui: &mut Ui,
    d: &Document,
    reveal: bool,
    layout: &mut crate::workspace::LayoutState,
) -> Option<Position> {
    let selection = &mut layout.selection;
    let r = ui.max_rect();
    let x = r.left();
    let y = r.top();
    let code = match &d.analysis.code {
        Some(Ok(c)) => d.book.view(c),
        other => {
            let error = other.as_ref().and_then(|c| c.as_ref().err());
            fit(
                ui,
                x + 18.,
                y + 26.,
                r.width() - 36.,
                error.map_or("Decompiling…", String::as_str),
                13.,
                if error.is_some() { NUMBER } else { DIM },
            );
            return None;
        }
    };
    let code = &*code;
    let mut jump = None;
    fill(ui, rect(x, y, r.width(), 29.), BAR);
    if tool(
        ui,
        rect(x + 4., y + 2., 150., 25.),
        &format!("{:016X}", code.entry),
        BLUE,
        "Go to function entry",
    ) {
        jump = Some(Position {
            view: View::Assembly,
            address: code.entry,
        });
    }
    let improve_width = if r.width() >= 510. { 116. } else { 74. };
    if r.width() >= 340.
        && tool(
            ui,
            rect(r.right() - 110. - improve_width, y + 2., improve_width, 25.),
            if improve_width > 80. {
                "Improve function"
            } else {
                "Improve"
            },
            TEAL,
            "Review assistant suggestions for this function",
        )
    {
        layout.improve = true;
    }
    let copy = ui.id().with("copied");
    let time = ui.input(|i| i.time);
    let copied = ui.data(|d| d.get_temp::<f64>(copy).is_some_and(|until| time < until));
    selection.begin(ui, code.lines.len());
    let picking = selection.active();
    if tool(
        ui,
        rect(r.right() - 106., y + 2., 102., 25.),
        if copied {
            "Copied"
        } else if picking {
            "Copy selection"
        } else {
            "Copy code"
        },
        if copied { TEAL } else { BLUE },
        &format!("Copy selection or entire pseudocode   {MOD}C"),
    ) || selection.copy
    {
        if picking {
            selection.copy = true;
        } else {
            ui.ctx().copy_text(code.lines.join("\n"));
        }
        ui.data_mut(|d| d.insert_temp(copy, time + 1.5));
        ui.ctx().request_repaint();
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(1550));
    }
    fit(
        ui,
        x + 165.,
        y + 14.,
        r.width() - 452. - improve_width,
        &code.name,
        13.,
        GOLD,
    );
    let summary = match code.warnings.len() {
        0 if code.original.is_some() => format!("{}   ·   reviewed", code.mode),
        0 => format!("{}   ·   inferred", code.mode),
        1 => format!("{}   ·   1 warning", code.mode),
        n => format!("{}   ·   {n} warnings", code.mode),
    };
    fit(
        ui,
        x + 160. + (r.width() - 450. - improve_width).max(0.),
        y + 14.,
        (r.width() - 274. - improve_width).clamp(0., 168.),
        &summary,
        12.,
        if code.warnings.is_empty() {
            DIM
        } else {
            NUMBER
        },
    );
    let mut height = r.height() - 29.;
    let mut close = false;
    let explanation = layout
        .explanation
        .as_ref()
        .filter(|(a, _)| a.entry == code.entry && a.revision == d.book.revision);
    if let Some((a, answer)) = explanation
        && height > 105.
    {
        let size = (height * 0.35).clamp(74., 145.);
        height -= size;
        let bounds = rect(x, y + 29. + height, r.width(), size);
        fill(ui, bounds, TAB);
        fill(
            ui,
            rect(bounds.left(), bounds.top(), bounds.width(), 1.),
            TEAL,
        );
        let mut note = child(ui, bounds.shrink(7.), "inline-help");
        note.spacing_mut().item_spacing = vec2(8., 4.);
        note.horizontal(|ui| {
            let range = if a.first == a.last {
                format!("Line {}", a.first)
            } else {
                format!("Lines {}–{}", a.first, a.last)
            };
            ui.colored_label(TEAL, format!("UDA   ·   {range}"));
            if ui.small_button("Dismiss").clicked() {
                close = true;
            }
        });
        ScrollArea::vertical()
            .id_salt(("explanation", code.entry, a.first))
            .show(&mut note, |ui| {
                ui.add(Label::new(answer).selectable(true).wrap());
            });
    }
    let mut inner = child(ui, rect(x, y + 29., r.width(), height), "pseudocode");
    let mut area = ScrollArea::both()
        .scroll_source(crate::selection::SCROLL)
        .id_salt(("pseudo", code.entry))
        .auto_shrink([false, false]);
    if reveal {
        let selected = code
            .calls
            .iter()
            .find(|(_, c)| c.address == d.position.address)
            .map(|(&i, _)| i);
        layout.cursor = layout.cursor.or(selected);
        area = area.scroll_offset(
            layout
                .offset
                .unwrap_or_else(|| vec2(0., selected.unwrap_or(0).saturating_sub(4) as f32 * 20.)),
        );
    }
    let width = r.width() - 12.;
    let output = area.show_rows(
        &mut inner,
        20.,
        code.lines.len() + code.warnings.len(),
        |ui, range| {
            let len = code.lines.len() + code.warnings.len();
            selection.track(ui, range.start, len, 20.);
            for i in range.clone() {
                let warning = i >= code.lines.len();
                let text = if warning {
                    &code.warnings[i - code.lines.len()]
                } else {
                    &code.lines[i]
                };
                let call = code.calls.get(&i);
                let (row, resp) = ui.allocate_exact_size(
                    vec2(width.max(96. + code.columns as f32 * 8.4), 20.),
                    Sense::click(),
                );
                if resp.clicked() {
                    layout.cursor = Some(i);
                }
                if layout.cursor == Some(i) {
                    fill(ui, row, SEL);
                    line(ui, row.left(), row.top(), 2., 20.);
                } else if resp.hovered() {
                    fill(ui, row, if call.is_some() { SEL } else { TAB });
                }
                let x = row.left();
                let y = row.center().y;
                if explanation.is_some_and(|(a,_)| (a.first..=a.last).contains(&(i+1))) ||
                    call.and_then(|site|site.target).is_some_and(|a|layout.inspecting.contains(&a)){
                    fill(ui,rect(row.left()+2.,row.top(),3.,row.height()),TEAL);
                }
                if warning {
                    mono(ui, x + 18., y, "!", 13., NUMBER);
                    mono(ui, x + 60., y, text, 13., NUMBER);
                    continue;
                }
                mono(ui, x + 8., y, &format!("{:>4}", i + 1), 12., FAINT);
                if call.is_some() {
                    label(ui, x + 44., y, "→", 13., BLUE);
                }
                let (target, over_variable) = tokens(ui, x + 62., y, code, i, &mut layout.token, d);
                if let Some(address) = target {
                    jump = Some(Position {
                        address,
                        view: if call.is_some_and(|c| c.target == Some(address))
                            && d.section(address).is_some_and(|s| s.code)
                        {
                            View::Pseudocode
                        } else {
                            View::Assembly
                        },
                    });
                } else if !over_variable && let Some(site) = call {
                    let dest = site
                        .target
                        .filter(|&a| d.section(a).is_some_and(|s| s.code));
                    if resp.clicked() {
                        jump = Some(Position {
                            address: dest.unwrap_or(site.address),
                            view: if dest.is_some() {
                                View::Pseudocode
                            } else {
                                View::Assembly
                            },
                        });
                    }
                    resp.clone()
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_ui(|ui| {
                            if let Some(a) = dest {
                                super::shell::preview(ui, d, a, &d.describe(a));
                            } else {
                                ui.label("Go to call instruction");
                            }
                        });
                }
                resp.context_menu(|ui| {
                    selection.menu(ui);
                    if ui.button("Improve function").clicked(){layout.improve=true;ui.close();}
                    if !selection.active() && ui.button("Explain this line").clicked() {
                        selection.draft = Some(format!(
                            "Explain line {} of the decompiled function at {:#x}. Check the underlying instructions and cite the evidence.\n\n{}",
                            i + 1,
                            code.entry, &text[..text.floor_char_boundary(4000)]
                        ));
                        layout.asking=Some(crate::workspace::Anchor{entry:code.entry,first:i+1,last:i+1,revision:d.book.revision});
                        ui.close();
                    }
                    if let Some(site) = call
                        && ui.button("Go to call instruction").clicked()
                    {
                        jump = Some(Position {
                            address: site.address,
                            view: View::Assembly,
                        });
                        ui.close();
                    }
                    if ui.button("Copy line").clicked() {
                        ui.ctx().copy_text(text.clone());
                        ui.close();
                    }
                    if ui.button("Copy pseudocode").clicked() {
                        ui.ctx().copy_text(code.lines.join("\n"));
                        ui.close();
                    }
                });
            }
            selection.finish(ui, range, len, 20., |i| {
                if let Some(line) = code.lines.get(i) {
                    vec![(62., 13.5, line.clone())]
                } else {
                    vec![(60., 13., code.warnings[i - code.lines.len()].clone())]
                }
            });
        },
    );
    if close {
        layout.explanation = None;
    }
    if selection.draft.is_some()
        && let Some([first, last]) = selection.rows()
    {
        layout.asking = Some(crate::workspace::Anchor {
            entry: code.entry,
            first,
            last,
            revision: d.book.revision,
        });
        if let Some(q) = &mut selection.draft {
            *q = format!("Function {:#x}, lines {first}–{last}. {q}", code.entry);
        }
    }
    layout.offset = Some(output.state.offset);
    jump
}

// Rewrite complete highlighted tokens only, retaining source rows and call links.
pub fn annotated(
    base: &crate::analysis::Code,
    book: &crate::notebook::Book,
) -> crate::analysis::Code {
    let mut code = base.clone();
    let mut comments = std::collections::BTreeMap::new();
    for n in &book.items {
        if matches!(n.kind.as_str(), "comment" | "type" | "structure") {
            let out = comments.entry(n.address).or_insert_with(String::new);
            if out.len() < 4096 {
                let label = if n.confirmed { "confirmed" } else { "proposed" };
                let text = format!("{} {} {} {}", label, n.kind, n.subject, n.text)
                    .replace("*/", "* /")
                    .replace(['\n', '\r'], " ");
                out.push_str(&format!(" /* {text} */"));
            }
        }
    }
    let local = book
        .items
        .iter()
        .filter(|n| n.address == base.entry)
        .collect::<Vec<_>>();
    if let Some(name) = book.aliases.get(&base.entry) {
        code.name.clone_from(name);
    }
    for (row, line) in code.lines.iter_mut().enumerate() {
        let mut start = 0;
        let mut out = String::new();
        let target = if row == 0 {
            Some(base.entry)
        } else {
            base.calls.get(&row).and_then(|s| s.target)
        };
        let mut named = false;
        for span in &base.spans[row] {
            let token = &line[start..span.end];
            let local_token = span.variable && !member_access(&line[..start]);
            start = span.end;
            let mut replacement = token;
            if local_token {
                if let Some(n) = local
                    .iter()
                    .find(|n| n.kind == "variable" && n.subject == token)
                {
                    replacement = &n.text;
                }
            } else if !named
                && span.color == GOLD
                && let Some(a) = target
                && let Some(alias) = book.aliases.get(&a)
                && (row == 0
                    || token == format!("sub_{a:x}")
                    || base.calls.get(&row).is_some()
                        && base.spans[row].iter().filter(|s| s.color == GOLD).count() == 1)
            {
                replacement = alias;
                named = true;
            }
            out.push_str(replacement);
        }
        let at = if row == 0 {
            Some(base.entry)
        } else {
            base.calls.get(&row).map(|c| c.address)
        };
        if let Some(comment) = at.and_then(|a| comments.get(&a)) {
            out.push_str(comment);
        }
        if out != *line {
            *line = out;
            code.spans[row] = highlight(line);
            code.columns = code.columns.max(line.chars().count());
        }
    }
    code
}
fn member_access(prefix: &str) -> bool {
    let prefix = prefix.trim_end();
    prefix.ends_with("->") || prefix.ends_with('.')
}

// Reuse the printer's token boundaries so a quote, field or comment
// cannot serve as evidence for a proposed local rename.
pub fn variable_on_line(
    c: &crate::analysis::Code,
    row: usize,
    name: &str,
    assignment: bool,
) -> bool {
    let Some((line, spans)) = c.lines.get(row).zip(c.spans.get(row)) else {
        return false;
    };
    let mut start = 0;
    spans.iter().any(|span| {
        let prefix = &line[..start];
        let token = &line[start..span.end];
        start = span.end;
        span.variable
            && token == name
            && !member_access(prefix)
            && (!assignment || line[start..].starts_with(" = "))
    })
}

pub fn has_variable(c: &crate::analysis::Code, name: &str) -> bool {
    (0..c.lines.len()).any(|i| variable_on_line(c, i, name, false))
}
