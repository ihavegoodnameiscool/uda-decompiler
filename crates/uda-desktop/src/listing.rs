use super::{model::*, paint::*};
use eframe::egui::*;
use egui_phosphor::regular as ic;

const ROW: f32 = 18.;
fn raw(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn operands(ui: &Ui, mut x: f32, y: f32, args: &str, selected: &mut String) {
    for token in args.split_inclusive([',', ' ', '[', ']', '!']) {
        let t = token.trim_end_matches([',', ' ', '[', ']', '!']);
        let color = if t.starts_with(['#', '$', '-']) || t.starts_with(|c: char| c.is_ascii_digit())
        {
            NUMBER
        } else {
            TEAL
        };
        let left = x;
        x = mono(ui, x, y, t, 13.5, color);
        if !t.is_empty() {
            let hit = rect(left, y - 9., x - left, 18.);
            if selected == t {
                fill(ui, hit, Color32::from_rgba_unmultiplied(96, 180, 255, 55));
            }
            if ui.rect_contains_pointer(hit) && ui.input(|i| i.pointer.primary_clicked()) {
                *selected = t.to_string();
                ui.ctx().request_repaint();
            }
        }
        x = mono(ui, x, y, &token[t.len()..], 13.5, DIM);
    }
}

#[derive(Clone, Copy)]
enum Row {
    Symbol(usize),
    Function(usize),
    Code(usize),
    End,
}
fn rows(d: &Document) -> Vec<Row> {
    let mut rows = vec![];
    for (i, ins) in d.listing.as_ref().unwrap().instructions.iter().enumerate() {
        if let Ok(idx) = d.names.binary_search_by_key(&ins.address, |n| n.address) {
            rows.push(Row::Symbol(idx));
        } else if let Some(idx) = d.analysis.function_at(ins.address)
            && d.analysis.functions[idx].address == ins.address
        {
            rows.push(Row::Function(idx));
        }
        rows.push(Row::Code(i));
    }
    rows.push(Row::End);
    rows
}

pub fn render(
    ui: &mut Ui,
    d: &mut Document,
    layout: &mut crate::workspace::LayoutState,
) -> Option<Position> {
    let mut r = ui.max_rect();
    if d.tabs.len() > 1 {
        super::shell::tabs(ui, d, r);
        r.min.y += 28.;
    }
    let x = r.left();
    let y = r.top();
    let end = r.right();
    let mut goto = None;
    fill(ui, rect(x, y, r.width(), 29.), TAB);
    for (start, width, view, icon, title) in [
        (x, 142., View::Assembly, ic::CODE, "Disassembly"),
        (x + 142., 108., View::Hex, ic::BINARY, "Hex view"),
        (
            x + 250.,
            132.,
            View::Pseudocode,
            ic::FUNCTION,
            "Pseudocode  F5",
        ),
    ] {
        if view == View::Pseudocode && !d.section(d.position.address).is_some_and(|s| s.code) {
            if tool(
                ui,
                rect(start, y, width, 29.),
                "References   X",
                BLUE,
                "Show cross-references",
            ) {
                layout.picker = Some(0);
            }
            continue;
        }
        let active = d.position.view == view;
        if tab(
            ui,
            rect(start, y, width, 29.),
            &format!("{icon}   {title}"),
            active,
        ) && !active
        {
            goto = Some(Position { view, ..d.position });
        }
    }
    if d.tabs.len() == 1
        && r.width() > 598.
        && tool(
            ui,
            rect(x + 387., y + 2., 26., 25.),
            ic::PLUS,
            DIM,
            "Open current location in a new tab",
        )
    {
        d.duplicate();
    }
    if r.width() > 555.
        && d.listing.is_some()
        && tool(
            ui,
            rect(end - 166., y + 2., 80., 25.),
            if layout.hide_bytes {
                "Show bytes"
            } else {
                "Hide bytes"
            },
            DIM,
            "Toggle instruction bytes",
        )
    {
        layout.hide_bytes ^= true;
        layout.selection = Default::default();
    }
    if tool(
        ui,
        rect(end - 80., y + 2., 32., 25.),
        ic::COPY,
        DIM,
        "Copy virtual address",
    ) {
        ui.ctx().copy_text(format!("{:#x}", d.position.address));
    }
    if let Some(address) = d.next()
        && tool(
            ui,
            rect(end - 42., y + 2., 34., 25.),
            ic::CARET_DOUBLE_RIGHT,
            BLUE,
            "Next page of instructions",
        )
    {
        goto = Some(Position {
            address,
            view: View::Assembly,
        });
    }
    let body = rect(x, y + 29., r.width(), r.height() - 29.);
    let mut inner = child(ui, body, "listing");
    let reveal = std::mem::take(&mut d.reveal);
    if reveal {
        layout.selection = d.viewport.selection.clone();
        layout.offset = d.viewport.offset;
        layout.token.clone_from(&d.viewport.token);
        layout.cursor = d.viewport.cursor;
    }
    let restore = if reveal { layout.offset } else { None };
    if d.position.view == View::Pseudocode {
        if d.analysis.code.is_none() {
            d.reveal = reveal;
        }
        return goto.or_else(|| crate::pseudocode::render(&mut inner, d, reveal, layout));
    }
    let mut area = ScrollArea::both()
        .scroll_source(crate::selection::SCROLL)
        .id_salt((d.position.view == View::Hex, d.listing.is_some()))
        .auto_shrink([false, false]);
    if let Some(v) = restore {
        area = area.scroll_offset(v);
    }
    let mut selected = None;
    let mut mark = None;
    let mut new_tab = false;
    let section = d.section(d.position.address).unwrap();
    let width = body.width();
    if let Some(list) = &d.listing {
        // Keep one page. A weak reference prevents allocator reuse from
        // pairing the old rows with a different file at the same address.
        let id = ui.id().with("visible_rows");
        let rows = ui.data_mut(|data| {
            let cached = data.get_temp_mut_or_insert_with(id, || {
                (
                    std::sync::Weak::<uda_core::Listing>::new(),
                    0usize,
                    std::sync::Arc::new(Vec::<Row>::new()),
                )
            });
            let page = std::sync::Arc::downgrade(list);
            if !cached.0.ptr_eq(&page) || cached.1 != d.analysis.functions.len() {
                *cached = (
                    page,
                    d.analysis.functions.len(),
                    std::sync::Arc::new(rows(d)),
                );
            }
            cached.2.clone()
        });
        let step = if ui.ctx().wants_keyboard_input() {
            0
        } else {
            ui.input(|i| {
                i.key_pressed(Key::ArrowDown) as isize - i.key_pressed(Key::ArrowUp) as isize
            })
        };
        if step != 0
            && let Ok(index) = list
                .instructions
                .binary_search_by_key(&d.position.address, |i| i.address)
            && let Some(next) = list.instructions.get(index.saturating_add_signed(step))
        {
            selected = Some(next.address);
            // A wheel scroll can leave the keyboard cursor outside the virtualised rows.
            if let Some(row) = rows.iter().position(
                |row| matches!(row,Row::Code(i) if list.instructions[*i].address==next.address),
            ) {
                let top = ui.data(|data| {
                    data.get_temp::<f32>(ui.id().with("listing_offset"))
                        .unwrap_or_default()
                });
                let pos = row as f32 * ROW;
                if pos < top || pos + ROW > top + body.height() - 12. {
                    area = area.vertical_scroll_offset((pos - body.height() / 2.).max(0.));
                }
            }
        }
        if reveal && restore.is_none() {
            let row=rows.iter().position(|row|matches!(row,Row::Code(i) if list.instructions[*i].address==d.position.address)).unwrap_or(0);
            area = area.scroll_offset(vec2(0., row.saturating_sub(5) as f32 * ROW));
        }
        let addr = 28.;
        let bytes_x = addr + 148.;
        let code = bytes_x
            + if layout.hide_bytes {
                6.
            } else if d.info().architecture == "Aarch64" {
                118.
            } else {
                186.
            };
        let visible = width - 12.;
        let content_width = visible.max(code + if d.book.items.is_empty() { 575. } else { 810. });
        let selection = &mut layout.selection;
        selection.begin(ui, rows.len() - 1);
        let output = area.show_rows(&mut inner, ROW, rows.len(), |ui, range| {
            selection.track(ui, range.start, rows.len() - 1, ROW);
            for i in range.clone() {
                let (row, response) =
                    ui.allocate_exact_size(vec2(content_width, ROW), Sense::click());
                let y = row.center().y;
                let left = row.left();
                let index = match rows[i] {
                    Row::Symbol(idx) | Row::Function(idx) => {
                        let name = if matches!(rows[i], Row::Function(_)) {
                            &d.analysis.functions[idx]
                        } else {
                            &d.names[idx]
                        };
                        fill(ui, row, rgb(0x292b2f));
                        line(ui, left, row.top(), row.width(), 1.);
                        label(ui, left + 7., y, ic::FUNCTION, 14., GOLD);
                        mono(ui, left + addr, y, &section.name, 12., DIM);
                        let right = mono(
                            ui,
                            left + bytes_x,
                            y,
                            &format!(
                                "{}:",
                                d.book.aliases.get(&name.address).unwrap_or(&name.short)
                            ),
                            13.5,
                            GOLD,
                        );
                        if name.full != name.short {
                            fit(
                                ui,
                                right + 21.,
                                y,
                                row.right() - right - 28.,
                                &name.full,
                                12.5,
                                FAINT,
                            );
                        }
                        if response.on_hover_text(&name.full).clicked() {
                            selected = Some(name.address);
                        }
                        continue;
                    }
                    Row::End => {
                        label(
                            ui,
                            left + addr,
                            y,
                            match list.stop {
                                uda_core::Stop::Limit => "End of page",
                                uda_core::Stop::SectionEnd => "End of section",
                                uda_core::Stop::InvalidOrTruncated => {
                                    "Invalid or truncated instruction"
                                }
                            },
                            12.,
                            DIM,
                        );
                        continue;
                    }
                    Row::Code(idx) => idx,
                };
                let ins = &list.instructions[index];
                let a = ins.address;
                let active = selected.unwrap_or(d.position.address) == a;
                if active || response.hovered() {
                    fill(ui, row, if active { SEL } else { TAB });
                }
                if active {
                    fill(ui, rect(left, row.top(), 2., ROW), BLUE);
                }
                if d.marks.contains(&a) {
                    label(ui, left + 6., y, ic::BOOKMARK_SIMPLE, 15., GOLD);
                } else if active {
                    label(ui, left + 6., y, ic::CARET_RIGHT, 14., BLUE);
                }
                mono(
                    ui,
                    left + addr,
                    y,
                    &format!("{a:016X}"),
                    12.5,
                    if active { TEXT } else { FAINT },
                );
                line(ui, left + bytes_x - 12., row.top(), 1., ROW);
                if !layout.hide_bytes {
                    let bytes = raw(&ins.bytes);
                    let short = if bytes.len() > 20 {
                        format!("{}…", &bytes[..20])
                    } else {
                        bytes
                    };
                    mono(
                        ui,
                        left + bytes_x,
                        y,
                        &short,
                        12.5,
                        if active { TEXT } else { FAINT },
                    );
                    if ins.bytes.len() > 7 {
                        response.clone().on_hover_text(raw(&ins.bytes));
                    }
                }
                let (mnemonic, args) = ins.text.split_once(' ').unwrap_or((&ins.text, ""));
                let upper = mnemonic.to_ascii_uppercase();
                let right = mono(ui, left + code, y, &upper, 13.5, TEXT);
                operands(
                    ui,
                    (left + code + 85.).max(right + 10.),
                    y,
                    args,
                    &mut layout.token,
                );
                let links = d.analysis.outgoing(a);
                if let Some(note) = d.book.comments.get(&a) {
                    let at = left + code + if links.len() == 0 { 345. } else { 575. };
                    fit(ui, at, y, 230., &format!("; {}", note), 12., TEAL);
                    response.clone().on_hover_text(note);
                }
                if let Some(link) = links.get(0) {
                    let target = d.describe(link.target);
                    let at = left + code + 345.;
                    let hit = rect(at, row.top(), 220., ROW);
                    fit(ui, at, y, 220., &format!("↗  {target}"), 12., BLUE);
                    if ui
                        .interact(hit, ui.id().with(("link", a)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_ui(|ui| super::shell::preview(ui, d, link.target, &target))
                        .clicked()
                    {
                        goto = Some(Position {
                            address: link.target,
                            view: View::Assembly,
                        });
                    }
                }
                if response.clicked() || response.secondary_clicked() && !selection.active() {
                    selected = Some(a);
                }
                if response.double_clicked() {
                    if let Some(link) = links.get(0) {
                        goto = Some(Position {
                            address: link.target,
                            view: View::Assembly,
                        });
                    } else {
                        mark = Some(a);
                    }
                }
                response.context_menu(|ui| {
                    selection.menu(ui);
                    if !selection.active() && ui.button("Ask assistant").clicked() {
                        selection.draft = Some(format!(
                            "Explain the instruction at {a:#x} in the context of its function."
                        ));
                        ui.close();
                    }
                    if ui.button("Open in new tab").clicked() {
                        new_tab = true;
                        goto = Some(Position {
                            address: a,
                            view: View::Assembly,
                        });
                        ui.close();
                    }
                    if ui.button("Decompile   F5").clicked() {
                        goto = Some(Position {
                            address: a,
                            view: View::Pseudocode,
                        });
                        ui.close();
                    }
                    for link in links.iter() {
                        if ui
                            .button(format!(
                                "Follow {}   {}",
                                link.kind,
                                d.describe(link.target)
                            ))
                            .clicked()
                        {
                            goto = Some(Position {
                                address: link.target,
                                view: View::Assembly,
                            });
                            ui.close();
                        }
                    }
                    for (title, text) in [
                        ("Copy address", format!("{a:#x}")),
                        ("Copy instruction", ins.text.clone()),
                        ("Copy bytes", raw(&ins.bytes)),
                    ] {
                        if ui.button(title).clicked() {
                            ui.ctx().copy_text(text);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Show in hex view").clicked() {
                        goto = Some(Position {
                            address: a,
                            view: View::Hex,
                        });
                        ui.close();
                    }
                    if ui
                        .button(if d.marks.contains(&a) {
                            "Remove bookmark"
                        } else {
                            "Add bookmark"
                        })
                        .clicked()
                    {
                        mark = Some(a);
                        ui.close();
                    }
                });
            }
            selection.finish(ui, range, rows.len() - 1, ROW, |i| match rows[i] {
                Row::Symbol(idx) | Row::Function(idx) => {
                    let name = if matches!(rows[i], Row::Symbol(_)) {
                        &d.names[idx]
                    } else {
                        &d.analysis.functions[idx]
                    };
                    vec![
                        (addr, 12., section.name.clone()),
                        (
                            bytes_x,
                            13.5,
                            format!(
                                "{}:",
                                d.book.aliases.get(&name.address).unwrap_or(&name.short)
                            ),
                        ),
                    ]
                }
                Row::Code(idx) => {
                    let ins = &list.instructions[idx];
                    let (op, args) = ins.text.split_once(' ').unwrap_or((&ins.text, ""));
                    let mut fields = vec![(addr, 12.5, format!("{:016X}", ins.address))];
                    if !layout.hide_bytes {
                        fields.push((bytes_x, 12.5, raw(&ins.bytes)));
                    }
                    fields.push((code, 13.5, op.to_ascii_uppercase()));
                    fields.push((code + 85., 13.5, args.to_owned()));
                    if let Some(link) = d.analysis.outgoing(ins.address).get(0) {
                        fields.push((code + 345., 12., format!("↗  {}", d.describe(link.target))));
                    }
                    fields
                }
                Row::End => vec![],
            });
        });
        layout.offset = Some(output.state.offset);
        ui.data_mut(|data| data.insert_temp(ui.id().with("listing_offset"), output.state.offset.y));
    } else if d.position.view == View::Assembly {
        if let Some(p) =
            crate::data::render(&mut inner, d, area, reveal && restore.is_none(), layout)
        {
            goto = Some(p);
        }
    } else {
        let bytes = d.bytes(section).unwrap();
        let literal = d.string_index(d.position.address).map(|i| &d.strings[i]);
        let columns = if width < 750. { 8 } else { 16 };
        let addr_width = 168.;
        let ascii = addr_width + columns as f32 * 24. + 16.;
        let offset = (d.position.address - section.address) as usize;
        if reveal && restore.is_none() {
            area = area.scroll_offset(vec2(0., (offset / columns).saturating_sub(4) as f32 * ROW));
        }
        let mut hex = child(
            &mut inner,
            rect(x, body.top() + 23., width, body.height() - 23.),
            "hex",
        );
        let selection = &mut layout.selection;
        let len = bytes.len().div_ceil(columns);
        selection.begin(ui, 0);
        let out = area.show_rows(&mut hex, ROW, len, |ui, range| {
            selection.track(ui, range.start, len, ROW);
            for i in range.clone() {
                let (row, _) = ui.allocate_exact_size(
                    vec2((width - 12.).max(ascii + columns as f32 * 9. + 15.), ROW),
                    Sense::hover(),
                );
                let base = i * columns;
                let y = row.center().y;
                let left = row.left();
                let a = section.address.saturating_add(base as u64);
                if i == offset / columns {
                    fill(ui, row, TAB);
                }
                mono(ui, left + 20., y, &format!("{a:016X}"), 12.5, DIM);
                for (j, &byte) in bytes[base..(base + columns).min(bytes.len())]
                    .iter()
                    .enumerate()
                {
                    let va = a.saturating_add(j as u64);
                    let cell = rect(left + addr_width + j as f32 * 24. - 4., row.top(), 24., ROW);
                    let ascii_cell = rect(left + ascii + j as f32 * 9., row.top(), 9., ROW);
                    let resp = ui.interact(cell, ui.id().with(va), Sense::click());
                    let chr = ui.interact(ascii_cell, ui.id().with(("ascii", va)), Sense::click());
                    let active = va == d.position.address;
                    if active
                        || literal.is_some_and(|s| s.contains(va))
                        || resp.hovered()
                        || chr.hovered()
                    {
                        for r in [cell, ascii_cell] {
                            fill(ui, r, if active { ACTIVE } else { LINE });
                        }
                    }
                    mono(
                        ui,
                        cell.left() + 4.,
                        y,
                        &format!("{byte:02X}"),
                        13.,
                        if !active && byte == 0 { FAINT } else { TEXT },
                    );
                    let c = if byte.is_ascii_graphic() {
                        byte as char
                    } else {
                        '.'
                    };
                    mono(
                        ui,
                        ascii_cell.left(),
                        y,
                        &c.to_string(),
                        13.,
                        if active { TEXT } else { DIM },
                    );
                    if resp.clicked() || chr.clicked() {
                        selected = Some(va);
                    }
                }
            }
            selection.finish(ui, range, len, ROW, |i| {
                let base = i * columns;
                let data = &bytes[base..(base + columns).min(bytes.len())];
                vec![
                    (
                        20.,
                        12.5,
                        format!("{:016X}", section.address.saturating_add(base as u64)),
                    ),
                    (addr_width, 13., raw(data)),
                    (
                        ascii,
                        13.,
                        data.iter()
                            .map(|&b| if b.is_ascii_graphic() { b as char } else { '.' })
                            .collect(),
                    ),
                ]
            });
        });
        layout.offset = Some(out.state.offset);
        let start = x - out.state.offset.x;
        fill(&inner, rect(x, body.top(), width, 23.), BAR);
        let y = body.top() + 11.;
        label(&inner, start + 20., y, "Address", 12., DIM);
        for j in 0..columns {
            mono(
                &inner,
                start + addr_width + j as f32 * 24.,
                y,
                &format!("{j:02X}"),
                12.,
                DIM,
            );
        }
        label(&inner, start + ascii, y, "ASCII", 12., DIM);
    }
    if new_tab {
        d.duplicate();
    }
    if let Some(a) = selected {
        d.position.address = a;
        ui.ctx().request_repaint();
    }
    if let Some(a) = mark {
        d.position.address = a;
        d.toggle();
    }
    goto
}
