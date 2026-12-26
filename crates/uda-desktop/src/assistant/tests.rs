use super::*;

fn fixture() -> Document {
    Document::open(std::env::current_exe().unwrap()).unwrap()
}
fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}})
}
fn mock(
    key: &str,
    _session: &str,
    body: Value,
    _: &mut dyn FnMut(&str) -> bool,
) -> Result<Value, String> {
    assert_eq!(key, "test-only");
    assert!(!body.to_string().contains("test-only"));
    let history = body["messages"].as_array().unwrap();
    if history.len() == 1 {
        return Ok(
            json!({"role":"assistant","tool_calls":[call("a","new_tab",json!({})),call("b","decompile",json!({}))]}),
        );
    }
    assert_eq!(history[2]["tool_call_id"], "a");
    assert_eq!(history[3]["tool_call_id"], "b");
    let output: Value = serde_json::from_str(history[3]["content"].as_str().unwrap()).unwrap();
    assert!(output["lines"].as_array().is_some_and(|l| !l.is_empty()));
    Ok(json!({"role":"assistant","content":"Read the recovered code."}))
}
fn run() -> Run {
    Run {
        seen: Default::default(),
        repeats: 0,
        wrap_up: false,
        focus: None,
        anchor: None,
        inspecting: vec![],
        investigation: None,
        messages: vec![json!({"role":"user","content":"Explain this"})],
        pending: Default::default(),
        rx: None,
        waiting: None,
        semantic: None,
        search: None,
        inspect: None,
        steps: 0,
        session: "test".into(),
        deltas: None,
        draft: String::new(),
        transport: mock,
    }
}
#[test]
fn review_and_decompile_then_continue() {
    let ctx = Context::default();
    let mut d = fixture();
    d.analysis.start(&ctx, d.data.clone());
    let mut l = workspace::LayoutState::default();
    let mut a = Assistant {
        key: "test-only".into(),
        run: Some(run()),
        ..Default::default()
    };
    a.run.as_mut().unwrap().request(&a.key, "fixture", &ctx);
    let start = Instant::now();
    while a.run.as_ref().unwrap().pending.is_empty() {
        a.advance(&ctx, &mut d, &mut l, None);
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(d.tabs.len(), 1);
    a.advance(&ctx, &mut d, &mut l, Some(true));
    assert_eq!(d.tabs.len(), 2);
    assert_eq!(d.position.view, View::Assembly);
    a.advance(&ctx, &mut d, &mut l, Some(true));
    assert_eq!(d.position.view, View::Pseudocode);
    while a.run.is_some() {
        d.analysis.poll(&ctx, &mut l.log, &d.strings);
        a.advance(&ctx, &mut d, &mut l, None);
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(a.lines.last().unwrap().text, "Read the recovered code.");
}
#[test]
fn reject_stop_reset_and_limits() {
    let mut d = fixture();
    let ctx = Context::default();
    let mut l = workspace::LayoutState::default();
    let mut r = run();
    r.accept(json!({"tool_calls":[call("a","bookmark",json!({})),call("b","new_tab",json!({}))]}))
        .unwrap();
    let mut a = Assistant {
        run: Some(r),
        ..Default::default()
    };
    a.advance(&ctx, &mut d, &mut l, Some(false));
    assert!(d.marks.is_empty());
    a.stop();
    a.advance(&ctx, &mut d, &mut l, Some(true));
    assert_eq!(d.tabs.len(), 1);
    a.auto = true;
    a.reset();
    assert!(!a.auto && a.lines.is_empty());
    let mut r = run();
    r.steps = 48;
    r.accept(json!({"tool_calls":[call("x","new_tab",json!({}))]}))
        .unwrap();
    assert_eq!(r.steps, 49);
    assert!(r.review(false));
    a.run = Some(r);
    a.stop();
    assert!(a.run.is_none());
    assert!(tools::execute("open_file", Default::default(), &mut d, &mut l).is_err());
    assert!(
        tools::execute(
            "jump",
            serde_json::from_value(json!({"address":"xyz"})).unwrap(),
            &mut d,
            &mut l
        )
        .is_err()
    );
    assert!(
        tools::execute(
            "switch_tab",
            serde_json::from_value(json!({"tab":0})).unwrap(),
            &mut d,
            &mut l
        )
        .is_err()
    );
    assert!(serde_json::from_value::<tools::Args>(json!({"path":"/tmp"})).is_err());
}
#[test]
fn tools_use_the_open_document() {
    let mut d = fixture();
    let mut l = workspace::LayoutState::default();
    let address = d.position.address;
    for tool in [
        "workspace",
        "assembly",
        "references",
        "bookmark",
        "new_tab",
        "hex_view",
        "data",
        "back",
        "forward",
        "show_references",
    ] {
        assert!(
            tools::execute(tool, Default::default(), &mut d, &mut l).is_ok(),
            "{tool}"
        );
    }
    assert!(d.marks.contains(&address));
    assert_eq!(d.tabs.len(), 2);
    let literal = &d.strings[0].text;
    let args = serde_json::from_value(json!({"query":clip(literal,80)})).unwrap();
    let v = match tools::execute("find_string", args, &mut d, &mut l).unwrap() {
        tools::Outcome::Done(v) => v,
        tools::Outcome::Searching(mut search) => loop {
            if let Some(v) = search.poll(&d) {
                break v;
            }
        },
        _ => panic!(),
    };
    assert!(!v["results"].as_array().unwrap().is_empty());
}

#[test]
fn approval_boundaries_and_persistent_notebook() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut d = fixture();
    d.book = notebook::Book::at(path.clone());
    let mut l = workspace::LayoutState::default();
    let a = d.position.address;
    let finding =
        json!({"address":hex(a),"kind":"finding","text":"Entry verified","evidence":[hex(a)]});
    let mut r = run();
    r.accept(json!({"tool_calls":[call("save","annotate",finding),call("attach","read_source",json!({"file":1}))]})).unwrap();
    let ctx = Context::default();
    let mut agent = Assistant {
        auto: true,
        run: Some(r),
        ..Default::default()
    };
    agent.advance(&ctx, &mut d, &mut l, None);
    assert!(!path.exists());
    agent.advance(&ctx, &mut d, &mut l, Some(true));
    agent.advance(&ctx, &mut d, &mut l, None);
    assert!(agent.run.as_ref().unwrap().review(true));
    let book = notebook::Book::at(path.clone());
    assert_eq!(book.items.len(), 1);
    assert!(!book.items[0].confirmed);
    assert_eq!(book.items[0].address, a);
    let bad = json!({"kind":"finding","text":"No evidence","address":hex(a)});
    assert!(
        tools::execute(
            "annotate",
            serde_json::from_value(bad).unwrap(),
            &mut d,
            &mut l
        )
        .is_err()
    );
    assert!(agent.export(&d, path.clone()).is_err());
    let mut other = notebook::Book::at(dir.path().join("other.json"));
    assert!(other.items.is_empty());
    other.save(vec![]).unwrap();
    agent.reset();
    assert!(agent.sources.is_empty());
    assert_eq!(d.book.items.len(), 1);
}

#[test]
fn schema_unique_and_parallel_queries_are_bounded() {
    let defs = tools::definitions();
    let mut names = std::collections::BTreeSet::new();
    for tool in &defs {
        let f = &tool["function"];
        assert!(names.insert(f["name"].as_str().unwrap()));
        for key in f["parameters"]["required"].as_array().unwrap() {
            assert!(!f["parameters"]["properties"][key.as_str().unwrap()].is_null());
        }
    }
    assert!(names.len() >= 30);
    let d = fixture();
    assert!(
        d.analysis
            .inspect("compare_functions", vec![d.position.address; 5], 0)
            .is_err()
    );
    let mut r = run();
    let calls = (0..16)
        .map(|i| call(&i.to_string(), "workspace", json!({})))
        .collect::<Vec<_>>();
    r.accept(json!({"tool_calls":calls})).unwrap();
    assert_eq!(r.steps, 16);
}

#[test]
fn structures_and_source_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = fixture();
    d.book = notebook::Book::at(dir.path().join("notes.json"));
    let mut l = workspace::LayoutState::default();
    let mut fields = json!({"address":hex(d.position.address),"subject":"Point","fields":[{"offset":0,"size":4,"name":"x","ty":"int"},{"offset":2,"size":4,"name":"y","ty":"int"}]});
    assert!(
        tools::execute(
            "structure_layout",
            serde_json::from_value(fields.clone()).unwrap(),
            &mut d,
            &mut l
        )
        .is_err()
    );
    fields["fields"][1]["offset"] = json!(4);
    assert!(
        tools::execute(
            "structure_layout",
            serde_json::from_value(fields.clone()).unwrap(),
            &mut d,
            &mut l
        )
        .is_ok()
    );
    assert!(d.book.items[0].text.contains("+0x4 int y"));
    d.book.items[0].confirmed = true;
    assert!(
        tools::execute(
            "structure_layout",
            serde_json::from_value(fields).unwrap(),
            &mut d,
            &mut l
        )
        .is_err()
    );
    let text = dir.path().join("test.h");
    std::fs::write(&text, "int sum(int, int);").unwrap();
    let mut agent = Assistant::default();
    agent.attach(text.clone()).unwrap();
    assert_eq!(agent.sources[0].0, "test.h");
    std::fs::write(&text, b"bin\0ary").unwrap();
    assert!(agent.attach(text).is_err());
    agent.key = "private dummy".into();
    let report = dir.path().join("result.md");
    agent.export(&d, report.clone()).unwrap();
    let content = std::fs::read_to_string(report).unwrap();
    assert!(
        content.contains("Point")
            && !content.contains("private dummy")
            && !content.contains("int sum")
    );
    agent.reset();
    assert!(agent.sources.is_empty());
}

#[test]
#[cfg(target_os = "macos")]
#[ignore = "Paid OpenCode Go integration test. Reads one key from stdin, sends only the compiled messages fixture."]
fn live_flash_fixture() {
    let (_dir, mut d, ctx, mut l) = compiled_program();
    let start = Instant::now();
    let address = d
        .analysis
        .functions
        .iter()
        .find(|f| f.short == "twice")
        .unwrap()
        .address;
    d.navigate(Position {
        address,
        view: View::Assembly,
    })
    .unwrap();
    let mut key = String::new();
    println!("Waiting for key on stdin");
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let mut agent=Assistant{key,model:"deepseek-v4.1-flash".into(),auto:true,
        prompt:"For a tiny local unit test, use decompile on the current function, then compare_functions on it and its callee together. Give the exact arithmetic result for input 7 with a one-sentence explanation. Use only those tools and no more than 4 actions.".into(),..Default::default()};
    agent.send(&ctx, &d, &l);
    while let Some(run) = &agent.run {
        assert!(run.steps <= 4 && start.elapsed() < Duration::from_secs(200));
        if let Some(call) = run.pending.front() {
            assert!(matches!(
                call["function"]["name"].as_str(),
                Some("decompile" | "compare_functions" | "assembly" | "cfg" | "arguments")
            ));
        }
        d.analysis.poll(&ctx, &mut l.log, &d.strings);
        agent.advance(&ctx, &mut d, &mut l, None);
        std::thread::sleep(Duration::from_millis(25));
    }
    for line in &agent.lines {
        if line.role != "You" {
            println!("{} {}", line.role, line.text);
        }
    }
    assert!(
        agent
            .lines
            .iter()
            .any(|line| line.role == "Action" && line.text.starts_with("decompile"))
    );
    assert!(
        agent
            .lines
            .iter()
            .any(|line| line.role == "Action" && line.text.starts_with("compare_functions"))
    );
    assert!(
        agent
            .lines
            .iter()
            .any(|line| line.role == "UDA" && line.text.contains("16"))
    );
}

fn investigation_mock(
    _: &str,
    _: &str,
    body: Value,
    _: &mut dyn FnMut(&str) -> bool,
) -> Result<Value, String> {
    let history = body["messages"].as_array().unwrap();
    let state: Value = serde_json::from_str(
        history.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .split_once('\n')
            .unwrap()
            .1,
    )
    .unwrap();
    let stage = state["provisional"].as_array().unwrap().len();
    let sites = state["observations"].as_array().unwrap();
    let say = |v: Value| Ok(json!({"role":"assistant","content":v.to_string()}));
    if state["steps"].as_array().unwrap().is_empty() {
        assert!(body.get("tools").is_none());
        return say(json!({"steps":["Inspect entry code","Check control flow"]}));
    }
    assert!(
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| Investigation::allowed(t["function"]["name"].as_str().unwrap()))
    );
    if sites.len() == stage {
        let name = ["decompile", "cfg", "assembly"][stage];
        return Ok(json!({"role":"assistant","tool_calls":[call(name,name,json!({}))]}));
    }
    assert_eq!(sites.len(), stage + 1);
    if stage < 2 {
        return say(
            json!({"text":(["Initial interpretation","Examined blocks"][stage]),"sites":[stage+1],"unresolved":false}),
        );
    }
    say(
        json!({"answer":"Reviewed entry","conclusions":[{"text":"Corrected after checking instructions","sites":[1,3],"unresolved":false},{"text":"Branch destination uncertain","sites":[2],"unresolved":true}]}),
    )
}

#[test]
fn investigation_runs_real_read_only_jobs_with_review_and_pause() {
    let ctx = Context::default();
    let mut d = fixture();
    let initial = d.position;
    d.analysis.start(&ctx, d.data.clone());
    let mut l = workspace::LayoutState::default();
    let mut r = run();
    r.messages
        .insert(0, json!({"role":"system","content":SYSTEM}));
    r.investigation = Some(Investigation::new(initial.address));
    r.transport = investigation_mock;
    r.request("", "fixture", &ctx);
    let mut agent = Assistant {
        open: true,
        ready: true,
        auto: false,
        run: Some(r),
        ..Default::default()
    };
    agent.toggle();
    agent.toggle();
    agent.advance(&ctx, &mut d, &mut l, Some(true));
    let i = agent.run.as_mut().unwrap().investigation.as_mut().unwrap();
    assert!(i.paused);
    i.paused = false;
    let mut actions = 0;
    let start = Instant::now();
    while let Some(r) = &agent.run {
        assert!(
            !r.investigation.as_ref().unwrap().paused,
            "{:?}",
            r.investigation.as_ref().unwrap().retry
        );
        let allow = r.review(false);
        if allow {
            actions += 1;
        }
        d.analysis.poll(&ctx, &mut l.log, &d.strings);
        agent.advance(&ctx, &mut d, &mut l, allow.then_some(true));
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(actions, 3);
    assert_eq!(d.position, initial);
    assert_eq!(d.tabs.len(), 1);
    let text = &agent.lines.last().unwrap().text;
    for expected in [
        "Reviewed entry",
        "Earlier assessment",
        "Corrected after checking",
        "Unresolved",
        "[3] assembly",
        &hex(initial.address),
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn investigation_rejects_writes_spurious_citations_and_repeated_evidence() {
    let mut r = run();
    r.investigation = Some(Investigation::new(4096));
    r.accept(json!({"content":r#"{"steps":["Read code","Check data"]}"#}))
        .unwrap();
    r.accept(json!({"tool_calls":[call("w","bookmark",json!({}))]}))
        .unwrap();
    assert_eq!(r.steps, 0);
    assert!(r.pending.is_empty());
    let read = json!({"tool_calls":[call("a","assembly",json!({}))]});
    r.accept(read.clone()).unwrap();
    r.reply(json!({"error":"User declined"}));
    let claim = json!({"content":r#"{"text":"claim","sites":[1],"unresolved":false}"#});
    r.accept(claim.clone()).unwrap();
    assert!(r.investigation.as_ref().unwrap().partial().is_empty());
    let evidence = json!({"instructions":[["0x1000","ret"]]});
    r.accept(read.clone()).unwrap();
    r.reply(evidence.clone());
    r.accept(claim.clone()).unwrap();
    r.accept(read).unwrap();
    r.reply(evidence);
    r.accept(claim.clone()).unwrap();
    assert_eq!(
        r.investigation
            .as_ref()
            .unwrap()
            .partial()
            .matches("claim")
            .count(),
        1
    );
    r.accept(claim.clone()).unwrap();
    assert!(r.accept(claim).is_err());
}

#[test]
fn investigation_disconnect_pauses_and_cancel_discards_queued_work() {
    let mut r = run();
    r.investigation = Some(Investigation::new(10));
    let (tx, rx) = mpsc::channel();
    r.rx = Some(rx);
    drop(tx);
    let mut a = Assistant {
        run: Some(r),
        ..Default::default()
    };
    let mut d = fixture();
    let mut l = workspace::LayoutState::default();
    let ctx = Context::default();
    a.advance(&ctx, &mut d, &mut l, None);
    let i = a.run.as_ref().unwrap().investigation.as_ref().unwrap();
    assert!(i.paused && i.retry.is_some());
    a.stop();
    a.advance(&ctx, &mut d, &mut l, Some(true));
    assert!(a.run.is_none());
}

#[test]
fn investigation_review_needs_fresh_evidence_to_resolve_uncertainty() {
    let mut i = Investigation::new(4096);
    i.finish_stage(r#"{"steps":["Read instructions","Check value"]}"#, 0)
        .unwrap();
    let read = call("1", "assembly", json!({"address":"0x1000"}));
    let asm = json!({"instructions":[["0x1000","ret"]]});
    assert_eq!(i.record(&read, &asm), [1]);
    i.finish_stage(r#"{"text":"Returns","sites":[1],"unresolved":false}"#, 1)
        .unwrap();
    let data = call("2", "data", json!({"address":"0x2000"}));
    assert_eq!(
        i.record(&data, &json!({"address":"0x2000","hex":"01"})),
        [2]
    );
    i.finish_stage(
        r#"{"text":"Meaning unknown","sites":[2],"unresolved":true}"#,
        2,
    )
    .unwrap();
    let mut response = json!({"answer":"reviewed","conclusions":[
        {"text":"Returns","sites":[1],"unresolved":false},
        {"text":"Value is one","sites":[2],"unresolved":false}
    ]});
    assert_eq!(i.record(&read, &asm), [1]);
    assert!(i.finish_stage(&response.to_string(), 3).is_err());
    let inspect = call("3", "references", json!({"address":"0x2000"}));
    assert_eq!(
        i.record(&inspect, &json!({"incoming":{"items":[{"from":"0x1000"}]}})),
        [3]
    );
    response["conclusions"][0]["sites"] = json!([1, 3]);
    assert!(i.finish_stage(&response.to_string(), 4).is_err());
    response["conclusions"][1]["sites"] = json!([2, 3]);
    assert!(
        i.finish_stage(&response.to_string(), 4)
            .unwrap()
            .unwrap()
            .contains("Meaning unknown")
    );
}

#[test]
fn investigation_retries_transport_without_replaying_tools_and_cancels_at_approval() {
    let mut d = fixture();
    let ctx = Context::default();
    let mut l = workspace::LayoutState::default();
    let mut r = run();
    r.messages
        .insert(0, json!({"role":"system","content":SYSTEM}));
    let mut i = Investigation::new(d.position.address);
    i.finish_stage(r#"{"steps":["Inspect entry","Trace calls"]}"#, 0)
        .unwrap();
    i.retry = Some("Interrupted".into());
    r.investigation = Some(i);
    r.transport = investigation_mock;
    let mut a = Assistant {
        run: Some(r),
        ..Default::default()
    };
    let start = Instant::now();
    loop {
        a.advance(&ctx, &mut d, &mut l, None);
        let run = a.run.as_ref().unwrap();
        if run.review(false) {
            assert_eq!(run.steps, 1);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(2));
    }
    a.stop();
    a.advance(&ctx, &mut d, &mut l, Some(true));
    assert!(a.run.is_none() && a.lines.iter().all(|l| l.role != "Action"));
}

#[test]
fn compact_chat_tabs_drafts_and_copy_stay_local() {
    let ctx = Context::default();
    setup(&ctx);
    let mut d = fixture();
    let mut l = workspace::LayoutState::default();
    let mut a = Assistant {
        open: true,
        ready: true,
        model: "offline".into(),
        ..Default::default()
    };
    let frame = |a: &mut Assistant, d: &mut Document, l: &mut workspace::LayoutState, events| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 540.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| a.panel(ui, d, l));
            },
        )
    };
    let click =
        |a: &mut Assistant, d: &mut Document, l: &mut workspace::LayoutState, text: &str| {
            let mut out = frame(a, d, l, vec![]);
            for _ in 0..3 {
                out = frame(a, d, l, vec![]);
            }
            let pos = out
                .shapes
                .iter()
                .find_map(|item| {
                    if let Shape::Text(t) = &item.shape
                        && t.galley.text() == text
                    {
                        // Right-aligned text is anchored at its right edge.
                        let pos = t.visual_bounding_rect().center();
                        if item.clip_rect.contains(pos) {
                            return Some(pos);
                        }
                    }
                    None
                })
                .unwrap_or_else(|| panic!("Missing visible {text}"));
            for pressed in [true, false] {
                out = frame(
                    a,
                    d,
                    l,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            out
        };
    click(&mut a, &mut d, &mut l, "Investigate");
    assert!(a.investigate);
    click(&mut a, &mut d, &mut l, "Explain function");
    assert!(a.prompt.starts_with("Decompile"));
    let draft = a.prompt.clone();
    click(&mut a, &mut d, &mut l, "Chat");
    assert!(!a.investigate && a.prompt == draft);
    let origin = d.position;
    a.question("Explain the entry".into(), origin);
    d.navigate(Position {
        address: origin.address,
        view: View::Hex,
    })
    .unwrap();
    assert_ne!(d.position, origin);
    click(
        &mut a,
        &mut d,
        &mut l,
        &format!("{}  {}", hex(origin.address), ic::ARROW_UP_RIGHT),
    );
    assert_eq!(d.position, origin);
    a.lines.clear();
    let answer = "**Total** uses `count`.\n```c\nreturn a + b;\n```";
    a.log("UDA", answer.into());
    let code = click(&mut a, &mut d, &mut l, ic::CLIPBOARD_TEXT);
    assert!(
        code.platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd,OutputCommand::CopyText(s) if s=="return a + b;"))
    );
    let out = click(&mut a, &mut d, &mut l, ic::COPY);
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd,OutputCommand::CopyText(s) if s==answer))
    );
    assert!(a.run.is_none());

    a.lines.clear();
    a.question("Inspect the entry".into(), origin);
    a.investigate = true;
    let mut r = run();
    let mut i = Investigation::new(origin.address);
    i.finish_stage(r#"{"steps":["Read entry","Check calls"]}"#, 0)
        .unwrap();
    i.finish_stage(r#"{"text":"Missing code","sites":[],"unresolved":true}"#, 1)
        .unwrap();
    i.paused = true;
    r.investigation = Some(i);
    a.run = Some(r);
    click(&mut a, &mut d, &mut l, "Read entry");
    let out = frame(&mut a, &mut d, &mut l, vec![]);
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text().contains("Missing code")))
    );
    click(&mut a, &mut d, &mut l, "Cancel");
    assert!(a.run.is_none());
}

#[test]
fn snippet_highlighting_keeps_unicode_and_line_breaks() {
    let source = "u64 input = 7;\nreturn log(\"Δ input\", input);";
    let job = crate::pseudocode::snippet(source);
    assert_eq!(job.text, source);
    assert!(
        job.sections
            .iter()
            .any(|s| s.format.color == BLUE && &source[s.byte_range.clone()] == "return")
    );
    assert!(
        job.sections
            .iter()
            .any(|s| s.format.color == TEAL && &source[s.byte_range.clone()] == "u64")
    );
}

#[cfg(target_os = "macos")]
pub(super) fn compiled_program() -> (tempfile::TempDir, Document, Context, workspace::LayoutState) {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("messages.dylib");
    assert!(
        std::process::Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-type=lib",
                "--emit=obj",
                "-Cpanic=abort",
                "-Copt-level=2",
                "tests/fixtures/messages.rs",
                "-o"
            ])
            .arg(dir.path().join("fixture.o"))
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("cc")
            .arg("-dynamiclib")
            .arg(dir.path().join("fixture.o"))
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let mut d = Document::open(binary).unwrap();
    d.book = notebook::Book::at(dir.path().join("test.json"));
    let ctx = Context::default();
    let mut l = workspace::LayoutState::default();
    d.analysis.start(&ctx, d.data.clone());
    let start = Instant::now();
    while !d.analysis.finished {
        d.analysis.poll(&ctx, &mut l.log, &d.strings);
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    (dir, d, ctx, l)
}

#[test]
fn chat_deltas_are_transient_until_the_final_answer() {
    let mut d = fixture();
    let mut l = workspace::LayoutState::default();
    let mut r = run();
    let (send, rx) = mpsc::channel();
    let (delta, deltas) = mpsc::channel();
    r.deltas = Some(deltas);
    r.rx = Some(rx);
    r.anchor = Some(workspace::Anchor {
        entry: d.position.address,
        first: 2,
        last: 3,
        revision: d.book.revision,
    });
    let mut agent = Assistant {
        run: Some(r),
        ..Default::default()
    };
    let ctx = Context::default();
    delta.send("Partial".into()).unwrap();
    agent.advance(&ctx, &mut d, &mut l, None);
    assert!(agent.lines.is_empty() && l.explanation.is_none());
    assert_eq!(agent.run.as_ref().unwrap().draft, "Partial");
    send.send(Ok(json!({"role":"assistant","content":"Full answer"})))
        .unwrap();
    agent.advance(&ctx, &mut d, &mut l, None);
    let (anchor, answer) = l.explanation.unwrap();
    assert_eq!((anchor.first, anchor.last), (2, 3));
    assert_eq!(answer, "Full answer");
    assert_eq!(agent.lines.len(), 1);
    assert!(delta.send("late reply".into()).is_err());
}

#[test]
fn markdown_citation_navigates_to_the_mapped_address() {
    let mut d = fixture();
    let addr = d.position.address;
    d.navigate(Position {
        address: addr,
        view: View::Hex,
    })
    .unwrap();
    let mut l = workspace::LayoutState::default();
    let mut a = Assistant {
        open: true,
        ready: true,
        ..Default::default()
    };
    let ctx = Context::default();
    setup(&ctx);
    a.log(
        "UDA",
        format!("### Test\nΔ `{addr:#x}`\n\n| A | B |\n|---|---|\n| 1 | 2 |"),
    );
    let mut render = |d: &mut Document, events| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 760.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| a.panel(ui, d, &mut l));
            },
        )
    };
    for _ in 0..12 {
        render(&mut d, vec![]);
    }
    let out = render(&mut d, vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|item| {
            if let Shape::Text(t) = &item.shape
                && t.galley.text().starts_with("Δ 0x")
            {
                Some(t.visual_bounding_rect().center())
            } else {
                None
            }
        })
        .unwrap();
    for pressed in [true, false] {
        render(
            &mut d,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(
        d.position,
        Position {
            address: addr,
            view: View::Assembly
        }
    );
}

#[test]
fn history_outlives_scrollback_and_keeps_first_and_last_results() {
    let mut agent = Assistant::default();
    agent.memory.begin("Find the record total", 0x100);
    for i in 0..48 {
        agent
            .memory
            .record(format!("observation-{i} {}", "δ".repeat(450)));
        agent.log("Action", format!("test {i}"));
        agent.log("Status", "ok".into());
    }
    agent.memory.finish("Check the second caller");
    agent.memory.begin("continue", 0x200);
    for _ in 0..110 {
        agent.log("Action", "other".into());
    }
    let v = agent.memory.history();
    assert_eq!(v[0]["question"], "Find the record total");
    assert_eq!(v[0]["origin"], "0x100");
    assert_eq!(v[1]["question"], "continue");
    let s = v.to_string();
    assert!(
        s.contains("observation-0 ")
            && s.contains("observation-47 ")
            && s.contains("second caller")
    );
    assert!(
        !memory::observation(
            &call("z", "read_source", json!({}))["function"],
            "private text"
        )
        .contains("private text")
    );
    agent.reset();
    assert_eq!(agent.memory.history(), json!([]));
}

#[test]
fn duplicate_loop_requests_a_final_answer_without_tools() {
    let mut r = run();
    r.repeats = 3;
    r.transport = |_, _, body, _| {
        assert!(body.get("tools").is_none() && body.get("tool_choice").is_none());
        assert!(
            body["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("checkpoint")
        );
        Ok(json!({"content":"partial"}))
    };
    r.request("", "test", &Context::default());
    assert_eq!(
        r.rx.take()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()["content"],
        "partial"
    );
}
#[test]
fn repeated_reads_are_distinct_from_paging_and_mutations() {
    let d = fixture();
    let mut r = run();
    assert!(!r.duplicate("find_string", r#"{"query":"config"}"#, &d));
    assert!(r.duplicate("find_string", r#"{"offset":0,"query":"config"}"#, &d));
    assert!(!r.duplicate("find_string", r#"{"query":"config","offset":32}"#, &d));
    for _ in 0..2 {
        assert!(!r.duplicate("new_tab", "{}", &d));
    }
}
#[cfg(target_os = "macos")]
#[test]
fn local_address_search_returns_the_literal_and_its_caller_without_api() {
    let (_dir, mut d, ctx, mut l) = compiled_program();
    let caller = d
        .analysis
        .functions
        .iter()
        .find(|f| f.short == "report_identity")
        .unwrap()
        .address;
    let mut a = Assistant {
        prompt: "/find Current identity is %d".into(),
        ..Default::default()
    };
    a.send(&ctx, &d, &l);
    while a.local.is_some() {
        a.advance(&ctx, &mut d, &mut l, None);
    }
    assert!(a.run.is_none() && a.session.is_none());
    let result = &a.lines.last().unwrap().text;
    assert!(
        result.contains("Current identity is %d") && result.contains(&hex(caller)),
        "{result}"
    );
    assert_eq!(a.memory.history(), json!([]));
    let mut s = tools::Search::local("report_identity");
    let result = s.poll(&d).unwrap();
    assert_eq!(result["results"][0]["address"], hex(caller));
    assert_eq!(result["results"][0]["match"], "exact");
}

#[test]
fn long_run_then_update_then_continue_carries_actual_search_result() {
    fn provider(
        _: &str,
        _: &str,
        body: Value,
        _: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Value, String> {
        let payload: Value =
            serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
        let q = payload["question"].as_str().unwrap();
        if q == "locate my symbol" {
            if body["messages"].as_array().unwrap().len() == 2 {
                return Ok(
                    json!({"tool_calls":[call("1","lookup_address",json!({"query":payload["current"]["address"]}))]}),
                );
            }
            assert!(body["tools"].is_array());
            return Ok(json!({"content":"Checked the name. Verify references next."}));
        }
        let old = &payload["prior_turns"][0];
        assert_eq!(old["question"], "locate my symbol");
        assert!(
            old["observations"][0]
                .as_str()
                .unwrap()
                .contains(old["origin"].as_str().unwrap())
        );
        assert!(
            old["answer"]
                .as_str()
                .unwrap()
                .contains("Verify references")
        );
        if q == "update?" {
            assert!(body.get("tools").is_none());
            return Ok(json!({"content":"One address found."}));
        }
        assert!(body["tools"].is_array());
        assert_eq!(payload["prior_turns"][1]["answer"], "One address found.");
        Ok(json!({"content":"Resumed"}))
    }
    let mut d = fixture();
    let ctx = Context::default();
    let mut l = workspace::LayoutState::default();
    let mut a = Assistant {
        auto: true,
        ..Default::default()
    };
    for q in ["locate my symbol", "update?", "continue"] {
        a.prompt = q.into();
        a.send_with(&ctx, &d, &l, provider);
        if q == "locate my symbol" {
            a.run.as_mut().unwrap().steps = 47;
        }
        let start = Instant::now();
        while a.run.is_some() {
            a.advance(&ctx, &mut d, &mut l, None);
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            a.lines.last().unwrap().role,
            "UDA",
            "{}",
            a.lines.last().unwrap().text
        );
    }
    assert_eq!(a.lines.last().unwrap().text, "Resumed");
}

#[test]
fn chat_and_investigation_allow_large_streamed_batches_and_followups() {
    let calls=(0..64).map(|i|json!({"index":i,"id":format!("id{i}"),"function":{"name":"assembly","arguments":"{}"}})).collect::<Vec<_>>();
    let wire = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"delta":{"tool_calls":calls},"finish_reason":"tool_calls"}]})
    );
    let reply = stream::decode(wire.as_bytes(), &mut |_| true).unwrap();
    for guided in [false, true] {
        let mut r = run();
        if guided {
            r.investigation = Some(Investigation::new(4096));
            r.accept(json!({"content":r#"{"steps":["Read code","Check data"]}"#}))
                .unwrap();
        }
        r.accept(reply.clone()).unwrap();
        assert_eq!(r.pending.len(), 64);
        for _ in 0..64 {
            r.reply(json!({"instructions":[["0x1000","ret"]]}));
        }
        r.accept(json!({"tool_calls":[call("next","assembly",json!({}))]}))
            .unwrap();
        assert_eq!(r.steps, 65);
        assert!(r.review(false));
        if let Some(i) = r.investigation {
            let mut body = json!({"messages":[{}],"tools":tools::definitions()});
            i.configure(&mut body);
            assert!(!body["tools"].as_array().unwrap().is_empty());
            assert!(!body.to_string().contains("actions_left_this_stage"));
        }
    }
}

#[test]
#[ignore = "Network check using a deliberately invalid credential and no document"]
fn go_transport_probe() {
    let response = post(
        "invalid-test-key",
        "uda-test",
        json!({"model":"deepseek-v4.1-flash","stream":true,"messages":[{"role":"user","content":"test"}]}),
        &mut |_| true,
    );
    assert!(
        matches!(response,Err(ref e) if e.contains("API key")||e.contains("Request rejected")),
        "{response:?}"
    );
}

#[test]
fn network_diagnostics_do_not_echo_request_data() {
    let message = network_error(ureq::Error::Io(std::io::Error::new(
        std::io::ErrorKind::ConnectionReset,
        "private request",
    )));
    assert!(!message.contains("private request"));
    assert!(message.contains("ConnectionReset"));
    assert!(network_error(ureq::Error::HostNotFound).contains("DNS"));
    assert!(network_error(ureq::Error::Timeout(ureq::Timeout::Global)).contains("Timed out"));
}
