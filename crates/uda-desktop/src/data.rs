//! A section is a sequence of labelled literals and runs of raw bytes.
//! Store one record per run, even when a section contains millions of bytes.
use crate::{model::*, paint::*};
use eframe::egui::*;
use uda_core::{Section, StringLiteral};

struct Run {
    row: usize,
    offset: usize,
    end: usize,
    literal: Option<usize>,
}
#[derive(Default)]
pub struct DataRows {
    runs: Vec<Run>,
    len: usize,
}
impl DataRows {
    fn push(&mut self, start: usize, end: usize, literal: Option<usize>) {
        if start >= end {
            return;
        }
        self.runs.push(Run {
            row: self.len,
            offset: start,
            end,
            literal,
        });
        self.len += if literal.is_some() {
            1
        } else {
            (end - start).div_ceil(8)
        };
    }
    pub fn new(section: &Section, bytes: &[u8], strings: &[StringLiteral]) -> Self {
        let mut rows = Self::default();
        let mut cursor = 0;
        let first = strings.partition_point(|s| s.address < section.address);
        for (idx, s) in strings.iter().enumerate().skip(first) {
            let start = (s.address - section.address) as usize;
            if start >= bytes.len() {
                break;
            }
            let stride = if s.wide { 2 } else { 1 };
            let mut end = start + s.text.len() * stride;
            if start < cursor || end > bytes.len() {
                continue;
            }
            if bytes
                .get(end..end + stride)
                .is_some_and(|b| b.iter().all(|&v| v == 0))
            {
                end += stride;
            }
            rows.push(cursor, start, None);
            rows.push(start, end, Some(idx));
            cursor = end;
        }
        rows.push(cursor, bytes.len(), None);
        rows
    }
    fn index(&self, offset: usize) -> usize {
        let run = &self.runs[self.runs.partition_point(|r| r.offset <= offset) - 1];
        run.row
            + if run.literal.is_some() {
                0
            } else {
                (offset - run.offset) / 8
            }
    }
    fn at(&self, row: usize) -> (usize, usize, Option<usize>) {
        let run = &self.runs[self.runs.partition_point(|r| r.row <= row) - 1];
        let start = run.offset + (row - run.row) * 8;
        (
            start,
            if run.literal.is_some() {
                run.end
            } else {
                run.end.min(start + 8)
            },
            run.literal,
        )
    }
}

pub fn label_for(s: &StringLiteral) -> String {
    let mut label = String::from(if s.wide { "w" } else { "a" });
    let mut upper = true;
    for c in s.text.chars().take(80) {
        if !c.is_ascii_alphanumeric() {
            upper = true;
            continue;
        }
        label.push(if upper { c.to_ascii_uppercase() } else { c });
        upper = false;
        if label.len() == 20 {
            break;
        }
    }
    if label.len() == 1 {
        label.push_str("String");
    }
    label
}

pub fn render(
    ui: &mut Ui,
    d: &Document,
    area: ScrollArea,
    reveal: bool,
    layout: &mut crate::workspace::LayoutState,
) -> Option<Position> {
    let section = d.section(d.position.address)?;
    let bytes = d.bytes(section)?;
    let rows = &d.data_rows;
    let current = rows.index((d.position.address - section.address) as usize);
    let step = if ui.ctx().wants_keyboard_input() {
        0
    } else {
        ui.input(|i| i.key_pressed(Key::ArrowDown) as isize - i.key_pressed(Key::ArrowUp) as isize)
    };
    let mut jump = None;
    let pos = |start: usize| Position {
        view: View::Assembly,
        address: section.address + start as u64,
    };
    if step != 0 {
        jump = Some(pos(rows
            .at(current.saturating_add_signed(step).min(rows.len - 1))
            .0));
    }
    let area = if reveal {
        area.scroll_offset(vec2(0., current.saturating_sub(5) as f32 * 19.))
    } else {
        area
    };
    let width = ui.available_width() - 12.;
    let prefix = section.name.chars().take(15).collect::<String>();
    let addr_width = (prefix.chars().count() + 18) as f32 * 7.8 + 25.;
    let selection = &mut layout.selection;
    selection.begin(ui, 0);
    let fields = |row| {
        let (start, end, idx) = rows.at(row);
        let literal = idx.map(|i| &d.strings[i]);
        let (name, op, value, zero) = if let Some(s) = literal {
            let stride = if s.wide { 2 } else { 1 };
            let text = if s.text.len() > 1024 {
                format!("{}…", &s.text[..1024])
            } else {
                s.text.clone()
            };
            (
                label_for(s),
                if s.wide { "DCW" } else { "DCB" },
                format!("{text:?}"),
                end - start > s.text.len() * stride,
            )
        } else {
            (
                String::new(),
                "DCB",
                bytes[start..end]
                    .iter()
                    .map(|v| format!("0x{v:02X}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                false,
            )
        };

        (name, op, value, zero)
    };
    let output = area.show_rows(ui, 19., rows.len, |ui, range| {
        selection.track(ui, range.start, rows.len, 19.);
        for row in range.clone() {
            let (start, _, idx) = rows.at(row);
            let address = pos(start).address;
            let literal = idx.map(|i| &d.strings[i]);
            let (name, op, value, zero) = fields(row);
            let count = d.analysis.incoming(address).len();
            let (r, resp) = ui.allocate_exact_size(
                vec2(width.max(addr_width + 350. + value.len() as f32 * 8.3), 19.),
                Sense::click(),
            );
            let y = r.center().y;
            let x = r.left() + addr_width;
            let active = row == current;
            if active || resp.hovered() {
                fill(ui, r, if active { SEL } else { TAB });
            }
            if active {
                fill(ui, rect(r.left(), r.top(), 2., 19.), BLUE);
            }
            mono(
                ui,
                r.left() + 12.,
                y,
                &format!("{prefix}:{address:016X}"),
                12.5,
                if active { GOLD } else { FAINT },
            );
            mono(ui, x, y, &name, 13., GOLD);
            mono(ui, x + 172., y, op, 13., DIM);
            let mut right = mono(
                ui,
                x + 216.,
                y,
                &value,
                13.5,
                if literal.is_some() {
                    rgb(0x99d891)
                } else {
                    NUMBER
                },
            );
            if zero {
                right = mono(ui, right, y, ", 0", 13.5, NUMBER);
            }
            if count > 0 {
                let end = mono(
                    ui,
                    right + 22.,
                    y,
                    &format!("; {count} xref{}", if count == 1 { "" } else { "s" }),
                    12.,
                    BLUE,
                );
                let hit = rect(right + 18., r.top(), end - right - 12., r.height());
                if ui
                    .interact(hit, ui.id().with(("xrefs", address)), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Show cross-references   X")
                    .clicked()
                {
                    jump = Some(pos(start));
                    layout.picker = Some(0);
                }
            }
            if resp.clicked() || resp.secondary_clicked() && !selection.active() {
                jump = Some(pos(start));
            }
            if resp.double_clicked() && literal.is_some() {
                jump = Some(pos(start));
                layout.picker = Some(0);
            }
            resp.context_menu(|ui| {
                selection.menu(ui);
                if !selection.active() && ui.button("Ask assistant").clicked() {
                    selection.draft = Some(format!(
                        "Show references to {address:#x} and explain how this data is used."
                    ));
                    ui.close();
                }
                if ui.button("Show cross-references   X").clicked() {
                    jump = Some(pos(start));
                    layout.picker = Some(0);
                    ui.close();
                }
                if let Some(s) = literal
                    && ui.button("Copy string").clicked()
                {
                    ui.ctx().copy_text(s.text.clone());
                    ui.close();
                }
                if ui.button("Copy address").clicked() {
                    ui.ctx().copy_text(format!("{address:#x}"));
                    ui.close();
                }
                if ui.button("Show in hex view").clicked() {
                    jump = Some(Position {
                        address,
                        view: View::Hex,
                    });
                    ui.close();
                }
            });
        }
        selection.finish(ui, range, rows.len, 19., |row| {
            let address = pos(rows.at(row).0).address;
            let (name, op, mut value, zero) = fields(row);
            if zero {
                value.push_str(", 0");
            }
            vec![
                (12., 12.5, format!("{prefix}:{address:016X}")),
                (addr_width, 13., name),
                (addr_width + 172., 13., op.to_owned()),
                (addr_width + 216., 13.5, value),
            ]
        });
    });
    layout.offset = Some(output.state.offset);
    jump
}

#[test]
fn mixed_rows_preserve_gaps_terminators_and_interior_addresses() {
    let s = Section {
        name: "data".into(),
        address: 100,
        size: 25,
        file_offset: Some(0),
        file_size: 25,
        code: false,
    };
    let bytes = b"0123456789Hello\0W\0i\0d\0e\0!";
    let strings = [
        StringLiteral {
            address: 110,
            text: "Hello".into(),
            wide: false,
        },
        StringLiteral {
            address: 116,
            text: "Wide".into(),
            wide: true,
        },
    ];
    let rows = DataRows::new(&s, bytes, &strings);
    assert_eq!(rows.len, 5);
    assert_eq!(rows.at(2), (10, 16, Some(0)));
    assert_eq!(rows.at(3), (16, 24, Some(1)));
    for off in 0..bytes.len() {
        let (a, b, _) = rows.at(rows.index(off));
        assert!((a..b).contains(&off));
    }
}
