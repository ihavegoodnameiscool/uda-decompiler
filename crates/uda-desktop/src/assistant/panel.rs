use super::*;

use super::conversation::{self, RULE, SURFACE, WELL};

fn icon(ui: &mut Ui, glyph: &str, hint: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        Button::new(RichText::new(glyph).size(17.).color(DIM))
            .frame_when_inactive(false)
            .min_size(vec2(24., 24.)),
    )
    .on_hover_text(hint)
    .clicked()
}

impl Assistant {
    pub fn panel(&mut self, body: &mut Ui, d: &mut Document, l: &mut workspace::LayoutState) {
        if !self.open {
            return;
        }
        let max_width = (body.available_width() - 494.).clamp(326., 620.);
        SidePanel::right("assistant")
            .resizable(true)
            .default_width(420.)
            .width_range(326. ..=max_width)
            .frame(
                Frame::NONE
                    .fill(SURFACE)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show_inside(body, |ui| self.contents(ui, d, l));
    }

    fn header(&mut self, ui: &mut Ui, d: &Document, follow_key: Id) {
        let idle = self.run.is_none();
        ui.horizontal(|ui| {
            conversation::mark(ui, 20.);
            ui.label(RichText::new("Assistant").size(16.).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                if icon(ui, ic::X, "Close assistant", true) {
                    self.toggle()
                }
                if icon(ui, ic::GEAR_SIX, "Assistant settings", idle) {
                    self.settings = !self.settings;
                    self.notes = false;
                    self.map_open = false;
                }
                if icon(
                    ui,
                    ic::BROOM,
                    "Clear chat, attachments and automatic permission",
                    idle,
                ) {
                    self.reset()
                }
                if !self.lines.is_empty()
                    && !self.map_open
                    && !self.settings
                    && !self.notes
                    && ui.data(|v| v.get_temp::<bool>(follow_key.with("more")).unwrap_or(false))
                    && icon(ui, ic::ARROW_DOWN, "Scroll to latest", true)
                {
                    ui.data_mut(|v| v.insert_temp(follow_key.with("latest"), true));
                }
            });
        });
        if self.batch.is_none() && self.focus.is_none() {
            conversation::header_tabs(ui, self, d.book.stage.is_some());
        }
    }

    fn contents(&mut self, ui: &mut Ui, d: &mut Document, l: &mut workspace::LayoutState) {
        ui.set_min_width(ui.max_rect().width());
        ui.spacing_mut().item_spacing = vec2(6., 6.);
        let follow_key = ui.id().with("chat_scroll");
        let had_history = !self.lines.is_empty();
        self.header(ui, d, follow_key);
        if had_history && self.lines.is_empty() {
            l.explanation = None;
        }
        if !self.open {
            return;
        }
        let width = ui.available_width();
        if self.map_open {
            if let Some(prompt) = self.explorer.show(ui, d) {
                self.map_open = false;
                self.anchor = None;
                self.prompt = prompt;
                self.investigate = true;
            }
            return;
        }
        if self.notes {
            self.project(ui, d);
            return;
        }
        if self.settings {
            ui.strong("OpenCode Go");
            ui.label("API key");
            ui.add(
                TextEdit::singleline(&mut self.key)
                    .id(Id::new(("text_field", "api_key")))
                    .password(true)
                    .desired_width(width)
                    .hint_text("Paste a Go key"),
            );
            ui.small("Session only. You can also set OPENCODE_GO_API_KEY before launch.");
            ui.label("Model ID");
            ui.add(
                TextEdit::singleline(&mut self.model)
                    .id(Id::new(("text_field", "model")))
                    .desired_width(width),
            );
            ui.horizontal(|ui| {
                if ui.button("Done").clicked() {
                    self.settings = false;
                }
                if ui.button("Forget key").clicked() {
                    self.key.clear();
                }
            });
            ui.separator();
            ui.label("Requests go to OpenCode Go. Sending includes the prompt, recent chat and current location, including the highlighted name and line numbers. Tools can share code, symbols, strings or bytes from this file. Usage counts against your plan.");
            return;
        }

        let ctx = ui.ctx().clone();
        if let Some(batch) = &mut self.batch {
            if let Some(applied) = batch.show(ui, d) {
                self.batch = None;
                self.log(
                    "Status",
                    if applied {
                        "Selected improvements applied. Undo the batch in Project."
                    } else {
                        "Review discarded."
                    }
                    .into(),
                );
            }
            return;
        }
        if let Some(focus) = &self.focus {
            ui.heading("Improve function");
            ui.monospace(format!("{:#x}  {}", focus.code.entry, focus.code.name));
            ui.label("Ask OpenCode Go for a set of names and parameter types. Review each change locally before saving.");
            ui.label("This sends up to 100 pseudocode lines, input evidence, calls, warnings and up to three caller names and addresses.");
            ui.small("The model cannot run tools in this request.");
            if let Some(error) = &self.review_error {
                ui.colored_label(GOLD, error);
            }
            let valid = focus.matches(d);
            if !valid {
                ui.colored_label(
                    GOLD,
                    "The function or project changed. Cancel and reopen Improve function.",
                );
            }
            let ready = !self.key.trim().is_empty() && !self.model.trim().is_empty();
            if !ready && ui.link("Configure OpenCode Go").clicked() {
                self.settings = true;
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        ready && valid,
                        Button::new(if self.review_error.is_some() {
                            "Retry improvements"
                        } else {
                            "Request improvements"
                        })
                        .fill(ACTIVE),
                    )
                    .clicked()
                {
                    self.send(&ctx, d, l);
                }
                if ui.button("Cancel").clicked() {
                    self.focus = None;
                    self.review_error = None;
                }
            });
            return;
        }
        let mut decision = None;
        TopBottomPanel::bottom("assistant_prompt")
            .frame(Frame::NONE.fill(SURFACE))
            .show_inside(ui, |ui| {
                ui.add_space(5.);
                if self.local.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Searching local index…");
                        if ui.button("Stop").clicked() {
                            self.stop();
                        }
                    });
                } else if self.run.is_none() {
                    self.composer(ui, d, l);
                } else {
                    self.activity(ui, &mut decision);
                }
            });
        let (previous, near_end) = ui
            .data(|v| v.get_temp::<(u64, bool)>(follow_key))
            .unwrap_or((0, true));
        let arriving = near_end
            && previous != self.serial
            && self.lines.last().is_some_and(|m| m.role == "UDA");
        let latest = follow_key.with("latest");
        let jump = ui
            .data_mut(|v| v.remove_temp::<bool>(latest))
            .unwrap_or(false);
        let history = ScrollArea::vertical()
            .id_salt(("conversation", self.lines.is_empty()))
            .stick_to_bottom(!self.lines.is_empty() && !arriving)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(6.);
                if !self.plan.is_empty() && !self.investigate {
                    ui.strong("Investigation plan");
                    ui.label(&self.plan);
                    if self.run.is_none() && ui.small_button("Save plan to project").clicked() {
                        self.status = d
                            .book
                            .put(notebook::Note {
                                address: d.position.address,
                                kind: "plan".into(),
                                subject: String::new(),
                                text: self.plan.clone(),
                                confirmed: false,
                                evidence: vec![],
                            })
                            .map_or_else(|e| e, |_| "Plan saved".into());
                        self.notes = true;
                    }
                    ui.separator();
                }

                if self.lines.is_empty() {
                    self.shortcuts(ui, d, l);
                } else {
                    self.messages(ui, d, l, arriving);
                    if let Some(run)=&self.run && !run.draft.is_empty() && run.focus.is_none() && run.investigation.is_none(){
                        ui.horizontal(|ui|{conversation::mark(ui,17.);ui.colored_label(TEAL,"UDA");});
                        answer(ui,&run.draft,d,l);
                    }
                    if self.run.is_none() && self.lines.last().is_some_and(|m|m.role=="UDA"){
                        ui.horizontal_wrapped(|ui|{
                            if d.position.view==View::Pseudocode && d.analysis.code.as_ref().is_some_and(Result::is_ok){
                                if ui.add(Button::new("Improve function").min_size(vec2(114.,25.)).fill(SEL)).clicked(){self.improve(d);}
                                if ui.add(Button::new("Check instructions").min_size(vec2(118.,25.)).fill(BAR)).clicked(){self.draft(format!("Check the last explanation against the instructions at {:#x}. Cite discrepancies.",d.position.address));}
                            }else if d.string_index(d.position.address).is_some(){
                                if ui.small_button("Find uses").clicked(){self.draft(format!("Show how the string at {:#x} is used by its callers.",d.position.address));}
                            }else if ui.small_button("Trace callers").clicked(){self.draft(format!("Trace the callers of {:#x} and explain their arguments.",d.position.address));}
                            if ui.add(Button::new("Investigate further").min_size(vec2(118.,25.)).fill(BAR)).clicked(){self.investigate=true;self.draft("Independently check the last answer. Follow the references and explain any conflicting evidence.".into());}
                        });
                    }
                    if let Some(run) = &mut self.run
                        && let Some(i) = &mut run.investigation
                    {
                        let serial = self
                            .lines
                            .iter()
                            .rev()
                            .find(|line| line.role == "You")
                            .map(|line| line.serial);
                        ui.push_id((&run.session, serial), |ui| i.checklist(ui, run.steps));
                    }
                }
                if jump {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
        let gap = history.content_size.y - history.inner_rect.height() - history.state.offset.y;
        ui.data_mut(|v| {
            v.insert_temp(
                follow_key,
                (self.serial, self.lines.is_empty() || gap <= 12.),
            )
        });
        ui.data_mut(|v| {
            v.insert_temp(follow_key.with("more"), gap > 60. && !self.lines.is_empty())
        });
        self.advance(&ctx, d, l, decision);
    }
    fn activity(&mut self, ui: &mut Ui, decision: &mut Option<bool>) {
        if let Some(run) = &mut self.run
            && let Some(i) = &mut run.investigation
        {
            if i.controls(ui) {
                self.stop();
                return;
            }
            if i.paused {
                return;
            }
        }
        if let Some(run) = &self.run {
            let guided = run.investigation.is_some();
            if !guided {
                ui.label(
                    RichText::new(if run.focus.is_some() {
                        "Reviewing function…".into()
                    } else if run.wrap_up {
                        "Summarizing findings…".into()
                    } else {
                        format!("{} actions requested", run.steps)
                    })
                    .color(DIM)
                    .size(12.),
                );
            }
            if let Some(call) = run.pending.front() {
                let f = &call["function"];
                let args =
                    serde_json::from_str::<Value>(f["arguments"].as_str().unwrap_or_default())
                        .unwrap_or_default();
                let subject = args["query"]
                    .as_str()
                    .or_else(|| args["address"].as_str())
                    .unwrap_or_default();
                ui.add(
                    Label::new(
                        RichText::new(format!(
                            "{} · {} {}",
                            if run.review(self.auto) {
                                "Awaiting approval"
                            } else {
                                "Running"
                            },
                            f["name"].as_str().unwrap_or("").replace('_', " "),
                            subject
                        ))
                        .size(12.)
                        .color(TEAL),
                    )
                    .truncate(),
                );
            } else if run.rx.is_some()
                && let Some(last) = self
                    .lines
                    .iter()
                    .rev()
                    .take_while(|m| m.role != "You")
                    .find(|m| m.role == "Action")
                && let Some((_, summary)) = last.text.split_once('\n')
            {
                ui.add(
                    Label::new(
                        RichText::new(format!("Last result · {summary}"))
                            .size(12.)
                            .color(TEAL),
                    )
                    .truncate(),
                )
                .on_hover_text(summary);
            }
            if run.review(self.auto)
                && let Some(call) = run.pending.front()
            {
                let f = &call["function"];
                ui.add_space(2.);
                ui.strong(match f["name"].as_str() {
                    Some("annotate" | "structure_layout") => {
                        "Save this local annotation or replace its previous value?"
                    }
                    Some("read_source") => {
                        "Share up to 80 lines of attached text with OpenCode Go?"
                    }
                    _ => "Allow this action and share its result?",
                });
                ScrollArea::vertical()
                    .id_salt("review")
                    .max_height(80.)
                    .show(ui, |ui| {
                        Frame::new()
                            .fill(BG)
                            .corner_radius(4)
                            .inner_margin(6)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "{}  {}",
                                            f["name"].as_str().unwrap(),
                                            f["arguments"].as_str().unwrap()
                                        ))
                                        .monospace()
                                        .color(DIM)
                                        .size(12.),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            });
                        if f["name"] == "read_source"
                            && let Ok(args) =
                                serde_json::from_str::<Value>(f["arguments"].as_str().unwrap())
                            && let Some((name, text)) = args["file"]
                                .as_u64()
                                .and_then(|i| i.checked_sub(1))
                                .and_then(|i| self.sources.get(i as usize))
                        {
                            ui.strong(name);
                            ui.monospace(
                                text.lines()
                                    .skip(args["offset"].as_u64().unwrap_or(0) as usize)
                                    .take(80)
                                    .map(|s| clip(s, 500))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            );
                        }
                    });
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            Button::new("Allow once")
                                .fill(ACTIVE)
                                .min_size(vec2(90., 25.)),
                        )
                        .clicked()
                    {
                        *decision = Some(true)
                    }
                    if ui
                        .add(Button::new("Decline").min_size(vec2(70., 25.)).fill(BAR))
                        .clicked()
                    {
                        *decision = Some(false)
                    }
                    if !guided && ui.button("Stop").clicked() {
                        self.stop();
                    }
                });
            } else {
                let status = if run.focus.is_some() {
                    "Preparing improvement proposals…"
                } else if !run.draft.is_empty() {
                    "Receiving reply…"
                } else if run.inspect.is_some() {
                    "Analyzing functions…"
                } else if run.search.is_some() || run.semantic.is_some() {
                    "Searching…"
                } else if run.waiting.is_some() {
                    "Decompiling…"
                } else if run.rx.is_some() {
                    "Waiting for OpenCode Go…"
                } else {
                    "Working in UDA…"
                };
                ui.horizontal(|ui| {
                    ui.set_height(28.);
                    ui.add(Spinner::new().size(15.).color(BLUE));
                    ui.label(status);
                    if !guided && ui.button("Stop").clicked() {
                        self.stop();
                    }
                });
            }
        }
    }
    fn composer(&mut self, ui: &mut Ui, d: &Document, l: &mut workspace::LayoutState) {
        let ctx = ui.ctx().clone();
        let id = Id::new(("text_field", "prompt"));
        let focused = ui.memory(|m| m.has_focus(id));
        let enter = focused && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        let t = ctx.animate_bool_with_time(id.with("focus"), focused, 0.14);
        let border = Color32::from_rgb(
            (68. + 45. * t) as u8,
            (76. + 103. * t) as u8,
            (88. + 167. * t) as u8,
        );
        let configured = !self.key.trim().is_empty() && !self.model.trim().is_empty();
        if self.resumable && self.prompt.is_empty() {
            ui.horizontal_wrapped(|ui|{
                ui.colored_label(TEAL,"Progress saved");
                if ui.small_button("Continue").clicked(){self.prompt="Continue from the last confirmed result.".into();}
                if ui.small_button("Get update").clicked(){self.investigate=false;self.prompt="Summarize the progress so far and what is still unknown. Do not run more tools.".into();}
            });
        }
        if self.investigate {
            ui.label(
                RichText::new("Read-only  ·  No action cap · May use multiple paid requests")
                    .size(11.)
                    .color(DIM),
            );
        }
        if l.selection.active()
            && ui
                .link(format!("{}  Insert selected text", ic::SELECTION_PLUS))
                .clicked()
        {
            l.selection.ask = true;
        }
        if let Some(anchor) = &self.anchor {
            let title = format!(
                "Explain lines {}–{} at {:#x}",
                anchor.first, anchor.last, anchor.entry
            );
            ui.horizontal(|ui| {
                ui.colored_label(TEAL, title);
                if icon(ui, ic::X, "Detach from pseudocode", true) {
                    self.anchor = None;
                }
            });
        }
        let mut send = false;
        Frame::new().fill(rgb(0x292d33)).stroke((1.,border)).corner_radius(8).inner_margin(10).show(ui,|ui|{
            ui.set_min_width(ui.available_width());
            if !self.lines.is_empty(){conversation::location(ui,d);ui.add_space(1.);}
            ScrollArea::vertical().id_salt("editor").max_height(100.).show(ui,|ui|{
                ui.add(TextEdit::multiline(&mut self.prompt).id(id).char_limit(8000)
                    .frame(false).margin(0).font(FontId::proportional(14.5))
                    .desired_width(ui.available_width()).desired_rows(2)
                    .hint_text(RichText::new(if self.investigate{"Describe what you want to trace…"}else if self.lines.is_empty(){"Ask about this location or /find a name…"}else{"Ask a follow-up…"}).color(DIM)));
            });
            ui.add_space(3.);
            if self.prompt.trim().is_empty(){self.anchor=None;}
            let local=self.prompt.trim().starts_with("/find ");
            let enabled=(configured||local)&&!self.prompt.trim().is_empty();
            ui.horizontal(|ui|{
                ui.set_height(28.);
                let permission=if self.auto{"Auto"}else{"Ask"};
                let tint=if self.auto{GOLD}else{DIM};
                let button=Button::new(RichText::new(format!("{}  {permission} {}",ic::SHIELD_CHECK,ic::CARET_DOWN)).size(13.).color(tint)).frame_when_inactive(false);
                eframe::egui::containers::menu::MenuButton::from_button(button).ui(ui,|ui|{
                    ui.set_max_width(240.);
                    ui.label("Tool permissions for this file");
                    ui.selectable_value(&mut self.auto,false,"Ask before each action");
                    ui.selectable_value(&mut self.auto,true,"Auto-approve for this file");
                    ui.small("Auto allows navigation, analysis and sharing results in both chat modes. Clear resets this permission.");
                });
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    let caption=if local{"Find"}else if self.investigate{"Start"}else{"Send"};
                    let button=Button::new(RichText::new(format!("{caption}  {}",ic::PAPER_PLANE_RIGHT)).size(13.).color(TEXT))
                        .fill(if enabled{rgb(0x2068b4)}else{LINE}).stroke(Stroke::NONE).corner_radius(5).min_size(vec2(70.,28.));
                    send=ui.add_enabled(enabled,button).on_hover_text(format!("{caption}  {MOD}↵")).clicked() || (enabled&&enter);
                    let model=if !configured{"Set up Go"}else if self.model=="deepseek-v4.1-flash"{"DeepSeek V4.1 Flash"}else{&self.model};
                    let config=Button::new(RichText::new(format!("{model}  {}",ic::CARET_DOWN)).size(12.).color(DIM)).truncate().frame_when_inactive(false);
                    if ui.add(config).on_hover_text("Model and API settings").clicked(){self.settings=true;}
                });
            });
        });
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(if self.prompt.trim().starts_with("/find ") {
                    "Local search · No API request"
                } else {
                    "Shares chat, location and tool results with OpenCode Go."
                })
                .size(11.)
                .color(FAINT),
            );
        });
        if send {
            self.send(&ctx, d, l);
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui, d: &mut Document, l: &mut workspace::LayoutState) {
        conversation::references(ui, d, l);
        if d.position.view == View::Pseudocode
            && !self.investigate
            && ui.link("Improve function").clicked()
        {
            self.improve(d);
        }
        ui.add_space(12.);
        ui.label(
            RichText::new(if self.investigate {
                "Investigation starters"
            } else {
                "Quick actions"
            })
            .size(14.)
            .strong(),
        );
        if !self.investigate
            && !d.book.items.is_empty()
            && ui
                .link(format!("Resume from {} saved notes", d.book.items.len()))
                .clicked()
        {
            self.prompt="Review the notebook and continue the saved investigation. Recheck evidence and distinguish proposed from confirmed findings.".into();
        }
        for (glyph, title, question) in [
            (
                ic::FUNCTION,
                "Explain function",
                "Decompile the current function. Explain its inputs, outputs, side effects and uncertain parts.",
            ),
            (
                ic::TREE_STRUCTURE,
                "Trace callers",
                "Show references to the current function. Trace a caller and explain how it uses the result.",
            ),
            (
                ic::TEXT_T,
                "Follow string",
                if self.investigate {
                    "Trace references to this string and compare how callers use it."
                } else {
                    "Show references to this string, then decompile a caller in a new tab and explain the usage."
                },
            ),
            (
                ic::BRACKETS_ANGLE,
                "Recover parameter types",
                "Decompile the active function and inspect its input_evidence and callers. If supported by the accesses, use review_input to propose one named parameter and its structure fields for me to review. Cite why each name is plausible.",
            ),
            (
                ic::GRAPH,
                "Map program flow",
                "Plan an investigation from the program entry, trace callees, compare related functions, and explain the main behavior with evidence.",
            ),
            (
                ic::SELECTION,
                "Check selection",
                "Explain the highlighted lines or name at this location. Check the underlying instructions when useful.",
            ),
        ] {
            if self.investigate && title == "Recover parameter types" {
                continue;
            }
            let (r, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::click());
            let t = ui.ctx().animate_bool_with_time(
                response.id.with("hover"),
                response.hovered(),
                0.10,
            );
            if t > 0. {
                ui.painter().rect_filled(r, 4., BAR.gamma_multiply(t));
            }
            let center = r.center().y;
            for (x, s, size, color) in [
                (r.left() + 7., glyph, 17., BLUE),
                (r.left() + 34., title, 14., TEXT),
                (r.right() - 23. + t * 3., ic::ARROW_UP_RIGHT, 14., FAINT),
            ] {
                ui.painter().text(
                    pos2(x, center),
                    Align2::LEFT_CENTER,
                    s,
                    FontId::proportional(size),
                    color,
                );
            }
            if response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(question)
                .clicked()
            {
                self.anchor = None;
                self.prompt = question.into();
                ui.memory_mut(|m| m.request_focus(Id::new(("text_field", "prompt"))));
            }
        }
    }

    fn messages(
        &self,
        ui: &mut Ui,
        d: &mut Document,
        l: &mut workspace::LayoutState,
        arriving: bool,
    ) {
        let mut n = 0;
        while n < self.lines.len() {
            let msg = &self.lines[n];
            let id = ui.id().with(("message", msg.serial));
            n += 1;
            if msg.role == "Action" {
                let start = n - 1;
                while n < self.lines.len() && self.lines[n].role == "Action" {
                    n += 1
                }
                conversation::actions(ui, id, &self.lines[start..n]);
                continue;
            }
            ui.push_id(id, |ui| {
                if n == self.lines.len() {
                    let now = ui.input(|i| i.time);
                    let began = ui.data_mut(|data| *data.get_temp_mut_or_insert_with(id, || now));
                    let elapsed = ((now - began) / 0.16).clamp(0., 1.) as f32;
                    if elapsed < 1. {
                        ui.set_opacity(1. - 0.8 * (1. - elapsed).powi(3));
                        ui.ctx().request_repaint();
                    }
                }
                if msg.role == "You" {
                    conversation::question(ui, msg, d, l);
                    ui.add_space(4.);
                } else if msg.role == "UDA" {
                    if arriving && n == self.lines.len() {
                        ui.scroll_to_cursor(Some(Align::TOP));
                    }
                    ui.add_space(3.);
                    ui.horizontal(|ui| {
                        conversation::mark(ui, 17.);
                        ui.label(RichText::new("UDA").size(13.).strong().color(TEAL));
                    });
                    answer(ui, &msg.text, d, l);
                    ui.horizontal(|ui| {
                        let key = id.with("copied");
                        let now = ui.input(|i| i.time);
                        let copied = ui.data(|v| v.get_temp::<f64>(key).is_some_and(|t| now < t));
                        if icon(
                            ui,
                            if copied { ic::CHECK } else { ic::COPY },
                            "Copy answer",
                            true,
                        ) {
                            ui.ctx().copy_text(msg.text.clone());
                            ui.data_mut(|v| v.insert_temp(key, now + 1.2));
                            ui.ctx().request_repaint_after(Duration::from_millis(1210));
                        }
                        let mut shown = std::collections::BTreeSet::new();
                        ui.horizontal_wrapped(|ui| {
                            for word in msg.text.split(|c: char| !c.is_ascii_alphanumeric()) {
                                if (word.starts_with("0x") || word.starts_with("0X"))
                                    && let Ok(a) = parse_va(word)
                                    && d.section(a).is_some()
                                    && shown.len() < 48
                                    && shown.insert(a)
                                    && ui
                                        .link(
                                            RichText::new(format!("{} {word}", ic::ARROW_UP_RIGHT))
                                                .color(BLUE)
                                                .size(12.),
                                        )
                                        .on_hover_text(d.describe(a))
                                        .clicked()
                                {
                                    if let Err(e) = d.navigate(Position {
                                        address: a,
                                        view: View::Assembly,
                                    }) {
                                        l.log.push(e);
                                    }
                                }
                            }
                        });
                    });
                    ui.add_space(14.);
                } else {
                    ui.add(
                        Label::new(RichText::new(&msg.text).size(12.).color(GOLD))
                            .wrap()
                            .selectable(true),
                    );
                }
            });
        }
    }
}

// Preserve unpaired delimiters and keep copy output identical to the provider response.
struct Evidence<'a> {
    doc: &'a Document,
    chosen: Option<u64>,
}

fn answer(ui: &mut Ui, text: &str, d: &mut Document, l: &mut workspace::LayoutState) {
    let mut links = Evidence {
        doc: d,
        chosen: None,
    };
    let mut remaining = text;
    while let Some((before, fence)) = remaining.split_once("```") {
        let (block, tail) = fence.split_once("```").unwrap_or((fence, ""));
        prose(ui, before.trim_end(), &mut links);
        let code = block
            .split_once('\n')
            .filter(|(lang, _)| {
                lang.len() <= 16
                    && lang
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_+-".contains(&c))
            })
            .map_or(block, |(_, s)| s)
            .trim_end();
        ui.add_space(4.);
        Frame::new()
            .fill(WELL)
            .stroke((1., RULE))
            .corner_radius(5)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let language = block.split_once('\n').map_or("", |(name, _)| name);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if code != block.trim_end() && !language.is_empty() {
                            if language == "c" { "C" } else { language }
                        } else {
                            "Code"
                        })
                        .size(12.)
                        .color(DIM),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon(ui, ic::CLIPBOARD_TEXT, "Copy code", true) {
                            ui.ctx().copy_text(code.into());
                        }
                    });
                });
                ui.add(
                    Label::new(crate::pseudocode::snippet(code))
                        .wrap()
                        .selectable(true),
                );
            });
        ui.add_space(4.);
        remaining = tail.trim_start();
    }
    prose(ui, remaining, &mut links);
    if let Some(address) = links.chosen
        && let Err(e) = d.navigate(Position {
            address,
            view: View::Assembly,
        })
    {
        l.log.push(e);
    }
}

fn prose(ui: &mut Ui, text: &str, links: &mut Evidence) {
    let mut lines = text.lines().peekable();
    let mut paragraph = String::new();
    let flush = |ui: &mut Ui, p: &mut String, links: &mut Evidence| {
        if !p.is_empty() {
            inline(ui, p.trim_end(), links);
            p.clear();
        }
    };
    while let Some(line) = lines.next() {
        let heading = line.trim_start_matches('#');
        let cells = |s: &str| {
            s.trim()
                .trim_matches('|')
                .split('|')
                .take(10)
                .map(|c| c.trim().to_owned())
                .collect::<Vec<_>>()
        };
        if line.contains('|')
            && lines.peek().is_some_and(|s| {
                s.contains('|')
                    && cells(s).iter().all(|c| {
                        let v = c.trim_matches(':');
                        v.len() >= 3 && v.bytes().all(|b| b == b'-')
                    })
            })
        {
            flush(ui, &mut paragraph, links);
            lines.next();
            let mut rows = vec![cells(line)];
            while lines.peek().is_some_and(|s| s.contains('|')) {
                rows.push(cells(lines.next().unwrap()));
            }
            let id = ui.next_auto_id();
            ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
                Grid::new(id.with("table"))
                    .striped(true)
                    .spacing(vec2(12., 6.))
                    .max_col_width(194.)
                    .show(ui, |ui| {
                        for (i, row) in rows.iter().enumerate() {
                            for cell in row {
                                if i == 0 {
                                    ui.label(RichText::new(cell).strong().color(BLUE));
                                } else {
                                    inline(ui, cell, links);
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
        } else if heading.len() < line.len() && heading.starts_with(' ') {
            flush(ui, &mut paragraph, links);
            ui.add_space(4.);
            ui.add(
                Label::new(
                    RichText::new(heading.trim().trim_matches('*'))
                        .size(16.)
                        .strong(),
                )
                .wrap()
                .selectable(true),
            );
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            flush(ui, &mut paragraph, links);
            inline(ui, &format!("•  {item}"), links);
        } else {
            paragraph.push_str(line);
            paragraph.push('\n');
        }
    }
    flush(ui, &mut paragraph, links);
}
fn inline(ui: &mut Ui, text: &str, links: &mut Evidence) {
    if text.is_empty() {
        return;
    }
    let mut job = text::LayoutJob::default();
    let normal = TextFormat {
        font_id: FontId::proportional(15.),
        color: TEXT,
        line_height: Some(21.),
        ..Default::default()
    };
    let mut rest = text;
    while let Some((n, token)) = ["`", "**"]
        .into_iter()
        .filter_map(|t| rest.find(t).map(|n| (n, t)))
        .min_by_key(|(n, _)| *n)
    {
        let Some((value, tail)) = rest[n + token.len()..].split_once(token) else {
            break;
        };
        job.append(&rest[..n], 0., normal.clone());
        let mut style = normal.clone();
        if token == "`" {
            style.font_id = FontId::monospace(13.);
            style.color = TEAL;
            style.background = WELL;
        } else {
            style.color = Color32::WHITE;
            style.font_id = FontId::proportional(16.);
        }
        job.append(value, 0., style);
        rest = tail;
    }
    job.append(rest, 0., normal);
    let mut sections = vec![];
    let mut addresses = vec![];
    // Split layout spans, never the selectable paragraph. Cursor offsets count characters.
    for part in &job.sections {
        let mut start = part.byte_range.start;
        let fragment = &job.text[part.byte_range.clone()];
        for token in fragment.split(|c: char| !c.is_ascii_alphanumeric()) {
            if !(token.starts_with("0x") || token.starts_with("0X")) {
                continue;
            }
            let Ok(a) = parse_va(token) else { continue };
            if links.doc.section(a).is_none() {
                continue;
            }
            let begin = token.as_ptr() as usize - job.text.as_ptr() as usize;
            let end = begin + token.len();
            if begin > start {
                let mut prior = part.clone();
                prior.byte_range = start..begin;
                sections.push(prior);
            }
            let mut link = part.clone();
            link.byte_range = begin..end;
            link.format.color = BLUE;
            link.format.underline = Stroke::new(1_f32, SEL);
            sections.push(link);
            addresses.push((begin, end, a));
            start = end;
        }
        if start < part.byte_range.end {
            let mut last = part.clone();
            last.byte_range.start = start;
            sections.push(last);
        }
    }
    if addresses.is_empty() {
        ui.add(Label::new(job).wrap().selectable(true));
        return;
    }
    job.sections = sections;
    job.wrap.max_width = ui.available_width().max(1.);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let resp = ui.add(
        Label::new(galley.clone())
            .selectable(true)
            .sense(Sense::click_and_drag()),
    );
    if let Some(pos) = resp.hover_pos() {
        let point = pos - resp.rect.min;
        let mut cursor = galley.cursor_from_pos(point);
        if point.x < galley.pos_from_cursor(cursor).left() {
            cursor.index = cursor.index.saturating_sub(1);
        }
        if let Some((byte, _)) = galley.text().char_indices().nth(cursor.index)
            && let Some(&(_, _, a)) = addresses
                .iter()
                .find(|&&(begin, end, _)| (begin..end).contains(&byte))
            && (galley.pos_from_cursor(cursor).left() - point.x).abs() < 16.
        {
            if resp.clicked() {
                links.chosen = Some(a);
            }
            resp.on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(links.doc.describe(a));
        }
    }
}
