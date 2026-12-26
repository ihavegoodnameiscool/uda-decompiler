//! Standalone little-endian fixtures. No cross compiler or executable input
//! from outside the test is needed.
use uda_analysis::{Abi, Error, Flow, Session};
use uda_core::Image;

const BASE: u64 = 0x401000;
fn elf(arch: u8, code: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 256];
    b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    b[16] = 2;
    b[18] = arch;
    b[20] = 1;
    b[24..32].copy_from_slice(&BASE.to_le_bytes());
    b[40] = 64;
    b[52] = 64;
    b[58] = 64;
    b[60] = 3;
    b[62] = 2;
    let text = &mut b[128..192];
    text[0] = 1;
    text[4] = 1;
    text[8] = 6;
    text[16..24].copy_from_slice(&BASE.to_le_bytes());
    text[25] = 1;
    text[32..40].copy_from_slice(&(code.len() as u64).to_le_bytes());
    b[196] = 3;
    b[216] = 240;
    b[224] = 7;
    b[240..247].copy_from_slice(b"\0.text\0");
    b.extend_from_slice(code);
    b
}
fn arm(words: &[u32]) -> Vec<u8> {
    elf(
        183,
        &words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<_>>(),
    )
}

#[test]
fn calls_are_not_part_of_the_callers_local_cfg() {
    // bl target; bl target; ret; target: add w0, w0, w1; ret
    let b = arm(&[0x94000003, 0x94000002, 0xd65f03c0, 0x0b010000, 0xd65f03c0]);
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    let g = s.graph(BASE).unwrap();
    assert_eq!(g.blocks.len(), 1);
    assert_eq!(g.blocks[0].instructions.len(), 3);
    assert_eq!(
        g.calls.iter().map(|c| c.address).collect::<Vec<_>>(),
        [BASE, BASE + 4]
    );
    let leaf = s.decompile(BASE + 12).unwrap();
    assert_eq!(leaf.inputs, ["x0", "x1"]);
    let mut trace = s.trace(BASE, 4, 64, false).unwrap();
    trace.restrict_to(BASE + 12).unwrap();
    assert_eq!((trace.nodes.len(), trace.edges.len()), (2, 2));
    let reverse = s.trace(BASE + 12, 1, 64, true).unwrap();
    assert_eq!(reverse.edges.len(), 2);
    assert!(reverse.edges.iter().all(|e| e.caller == BASE));
    assert!(matches!(trace.restrict_to(BASE + 4), Err(Error::NoPath(_))));
    assert!(matches!(
        s.graph(BASE + 1),
        Err(Error::Image(uda_core::Error::Alignment))
    ));
}
#[test]
fn recursive_cycle_and_limits() {
    // call self; ret
    let b = elf(62, &[0xe8, 0xfb, 0xff, 0xff, 0xff, 0xc3]);
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    let trace = s.trace(BASE, usize::MAX, 3, false).unwrap();
    assert_eq!(trace.nodes.len(), 1);
    assert_eq!(trace.edges[0].target, Some(BASE));
    assert_eq!(s.trace(BASE, 0, 1, false).unwrap().edges.len(), 0);
    assert!(matches!(s.trace(BASE, 3, 0, false), Err(Error::Limit)));
}
#[test]
fn unresolved_control_is_explicit() {
    // call rax; jmp rcx; ret
    let b = elf(62, &[0xff, 0xd0, 0xff, 0xe1, 0xc3]);
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    let r = s.decompile(BASE).unwrap();
    assert_eq!(r.graph.calls[0].target, None);
    assert_eq!(r.graph.warnings.len(), 2);
    assert_eq!(r.graph.blocks[0].instructions.len(), 2);
    assert!(r.pseudocode.contains("indirect_call(rax"));
}
#[test]
fn reachable_only_and_back_edges() {
    // skip invalid bytes, loop on a backward edge, return.
    let b = elf(
        62,
        &[0xeb, 0x02, 0x0f, 0x0b, 0x83, 0xff, 0x00, 0x75, 0xfb, 0xc3],
    );
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    let r = s.decompile(BASE).unwrap();
    assert_eq!(r.graph.blocks.len(), 3);
    assert_eq!(r.graph.blocks[1].successors, [BASE + 4, BASE + 9]);
    assert!(r.pseudocode.contains("while"));
    assert!(!r.pseudocode.contains("ud2"));
    assert_eq!(r.inputs, ["rdi"]);
}

#[test]
fn conditional_returns_form_a_guard() {
    // test edi,edi; je other; mov eax,1; ret; other: mov eax,2; ret
    let b = elf(
        62,
        &[
            0x85, 0xff, 0x74, 6, 0xb8, 1, 0, 0, 0, 0xc3, 0xb8, 2, 0, 0, 0, 0xc3,
        ],
    );
    let image = Image::parse(&b).unwrap();
    let r = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert_eq!(r.abi, Abi::SysV);
    let body = &r.pseudocode;
    assert!(
        body.contains(") return 2;\n    return 1;") || body.contains(") return 1;\n    return 2;"),
        "{body}"
    );
    assert!(body.contains("if (") && !body.contains("else"));
    assert!(!r.pseudocode.contains("goto"));
    assert_eq!(r.pseudocode.matches("return").count(), 2);
}
#[test]
fn unsupported_and_short_data_do_not_become_normal_returns() {
    let b = elf(62, &[0x0f, 0xa2, 0x0f]); // cpuid; truncated
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    let report = s.decompile(BASE).unwrap();
    assert!(report.pseudocode.contains("cpuid"));
    assert!(report.pseudocode.contains("unresolved_transfer"));
    assert_eq!(report.graph.warnings.len(), 2);
    assert!(matches!(s.graph(BASE + 2), Err(Error::Invalid(_))));
}
#[test]
fn conflicting_indirect_targets_do_not_become_direct() {
    // branch to two different pointer definitions and join at call rax.
    let b = elf(
        62,
        &[
            0x74, 9, 0x48, 0x8d, 0x05, 0xf7, 0xff, 0xff, 0xff, 0xeb, 7, 0x48, 0x8d, 0x05, 0, 0, 0,
            0, 0xff, 0xd0, 0xc3,
        ],
    );
    let image = Image::parse(&b).unwrap();
    let g = Session::new(&image).unwrap().graph(BASE).unwrap();
    assert_eq!(g.calls[0].target, None);
    assert!(!g.calls[0].inferred);
}
#[test]
fn bounded_walk_stops_even_without_a_return() {
    let b = elf(62, &vec![0x90; 9000]);
    let image = Image::parse(&b).unwrap();
    let g = Session::new(&image).unwrap().graph(BASE).unwrap();
    assert_eq!(g.blocks[0].instructions.len(), 8192);
    assert!(g.warnings.iter().any(|s| s.contains("budget")));
    assert!(matches!(g.blocks[0].instructions[0].flow, Flow::Next));
}

#[path = "../../uda-core/tests/fixtures/mod.rs"]
mod fixtures;

#[test]
fn pe_uses_win64_register_inputs() {
    let mut b = fixtures::pe();
    // lea eax,[rcx+rdx]; ret
    b[400] = 4;
    b[512..516].copy_from_slice(&[0x8d, 0x04, 0x11, 0xc3]);
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    let r = s.decompile(s.resolve(None).unwrap()).unwrap();
    assert_eq!(r.abi, Abi::Win64);
    assert_eq!(r.inputs, ["rcx", "rdx"]);
    assert!(r.pseudocode.contains("arg1 + arg2"), "{}", r.pseudocode);
    let program = r.ssa.unwrap();
    assert_eq!(
        program
            .inputs
            .iter()
            .map(|&id| program.values[id].location.as_str())
            .collect::<Vec<_>>(),
        ["rcx", "rdx"]
    );
}

#[test]
fn overflow_is_not_an_unsigned_comparison_to_zero() {
    // add eax,1; jb other; ret; other: ret
    let b = elf(62, &[0x83, 0xc0, 1, 0x72, 1, 0xc3, 0xc3]);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert!(d.expression.is_none());
    assert!(d.pseudocode.contains("flags("));
    assert!(d.graph.warnings.iter().any(|s| s.contains("flag")));
}
#[test]
fn loop_does_not_drop_its_register_updates() {
    // inc eax; jne start; ret
    let b = elf(62, &[0xff, 0xc0, 0x75, 0xfc, 0xc3]);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert!(d.expression.is_none());
    assert!(d.pseudocode.contains("rax ="));
    assert!(
        d.pseudocode.contains("while (rax != 0)"),
        "{}",
        d.pseudocode
    );
}
#[test]
fn bounded_trace_reports_truncation() {
    let b = arm(&[0x94000002, 0xd65f03c0, 0xd65f03c0]);
    let image = Image::parse(&b).unwrap();
    let t = Session::new(&image)
        .unwrap()
        .trace(BASE, 2, 1, false)
        .unwrap();
    assert_eq!(t.nodes.len(), 1);
    assert!(t.edges.is_empty());
    assert!(t.warnings.iter().any(|w| w.contains("limit")));
}

#[test]
fn indirect_branch_retains_the_computation_and_destination() {
    // mov rax,rdi; jmp rax
    let b = elf(62, &[0x48, 0x89, 0xf8, 0xff, 0xe0]);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert!(d.pseudocode.contains("rax = rdi;"));
    assert!(d.pseudocode.contains("indirect_jump(rax)"));
    assert!(d.graph.calls.is_empty());
    assert!(
        d.graph
            .warnings
            .iter()
            .any(|s| s.contains("indirect branch"))
    );
}

#[test]
fn indirect_tail_to_known_entry_is_marked_as_inferred() {
    // ret; lea rax,[rip-8]; jmp rax
    let b = elf(
        62,
        &[0xc3, 0x48, 0x8d, 0x05, 0xf8, 0xff, 0xff, 0xff, 0xff, 0xe0],
    );
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    let d = s.decompile(BASE + 1).unwrap();
    let edge = &d.graph.calls[0];
    assert!(edge.inferred && edge.tail);
    assert_eq!(edge.target, Some(BASE));
    assert_eq!(edge.address, BASE + 8);
    assert!(d.pseudocode.contains("inferred tail"));
    assert!(d.graph.warnings.is_empty());
    let t = s.trace(BASE + 1, 2, 10, false).unwrap();
    assert_eq!(t.nodes.len(), 2);
}

#[test]
fn arm_vector_pair_uses_sixteen_byte_stride() {
    // stp q0,q1,[x2]; ret
    let b = arm(&[0xad000440, 0xd65f03c0]);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert_eq!(
        d.pseudocode.matches("store128").count(),
        2,
        "{}",
        d.pseudocode
    );
    assert!(
        d.pseudocode.contains("store128(arg3, unknown_entry_v0);"),
        "{}",
        d.pseudocode
    );
    assert!(
        d.pseudocode
            .contains("store128((arg3 + 16), unknown_entry_v1);"),
        "{}",
        d.pseudocode
    );
    assert_eq!(d.rendering, uda_analysis::Rendering::PartialSsa);
}

#[test]
fn argument_writes_include_both_predecessors() {
    use uda_analysis::Source;
    // cbz w1,alt; mov w0,#1; b join; alt: mov w0,#2; join: bl callee; ret; callee: ret
    let b = arm(&[
        0x34000061, 0x52800020, 0x14000002, 0x52800040, 0x94000002, 0xd65f03c0, 0xd65f03c0,
    ]);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let args = d.call_inputs[0].arguments.as_ref().unwrap();
    assert_eq!(args[0].register, "x0");
    assert_eq!(
        args[0].sources,
        [Source::Write(BASE + 4), Source::Write(BASE + 12)]
    );
}

#[test]
fn scalar_conversion_preserves_unrelated_integer_call_results() {
    use uda_analysis::Source;
    // Same caller as the barrier test below, using the unscaled SCVTF d0,x2.
    let b = arm(&[
        0x94000005, 0x94000004, 0x9e620040, 0x94000002, 0xd65f03c0, 0x0b010000, 0xd65f03c0,
    ]);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let a = &d.call_inputs[2].arguments.as_ref().unwrap()[0];
    assert_eq!(a.sources, [Source::CallResult(BASE + 4)]);
    assert!(d.pseudocode.contains("fp_fromi64_64"), "{}", d.pseudocode);
}

#[test]
fn argument_search_respects_opaque_code_and_call_clobbers() {
    use uda_analysis::Source;
    // bl add; bl add; unsupported instruction; bl add; ret; add: add w0,w0,w1; ret
    let b = arm(&[
        0x94000005, 0x94000004, 0x9e42f440, 0x94000002, 0xd65f03c0, 0x0b010000, 0xd65f03c0,
    ]);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let sources = |n: usize, reg: usize| &d.call_inputs[n].arguments.as_ref().unwrap()[reg].sources;
    assert_eq!(sources(0, 0), &[Source::Entry]);
    assert_eq!(sources(1, 0), &[Source::CallResult(BASE)]);
    assert_eq!(sources(1, 1), &[Source::Clobbered(BASE)]);
    assert_eq!(sources(2, 0), &[Source::Unknown(BASE + 8)]);
}

#[path = "../benchmarks/interpreter.rs"]
mod interpreter;

fn decompile_x64(code: &[u8]) -> uda_analysis::Decompilation {
    let bytes = elf(62, code);
    let image = Image::parse(&bytes).unwrap();
    Session::new(&image).unwrap().decompile(BASE).unwrap()
}

#[test]
fn scalar_float_leaves_export_typed_arguments_and_the_fp_result() {
    // FADD S0,S0,S1 and ADDSS XMM0,XMM1 use different register views.
    let bytes = arm(&[0x1e212800, 0xd65f03c0]);
    let image = Image::parse(&bytes).unwrap();
    let arm = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let sse = decompile_x64(&[0xf3, 0x0f, 0x58, 0xc1, 0xc3]);
    for d in [arm, sse] {
        let text = &d.pseudocode;
        assert_eq!(d.rendering, uda_analysis::Rendering::FloatingSsa);
        assert!(text.contains("return (input0 + input1);"), "{text}");
        let c = d.c_source().unwrap();
        assert!(c.contains("(float input0, float input1)"), "{c}");
        assert!(
            !c.contains("uda_opaque") && !c.contains("uda_entry_"),
            "{c}"
        );
    }
}

#[test]
fn legacy_packed_shift_returns_both_lanes_instead_of_integer_arg_zero() {
    // USHR V0.2D,V0.2D,#9
    let bytes = arm(&[0x6f770400, 0xd65f03c0]);
    let image = Image::parse(&bytes).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let c = d.c_source().unwrap();
    assert!(
        c.contains("unsigned __int128 v0") && c.contains("a >> 9"),
        "{c}"
    );
    assert!(c.contains("return v0;"), "{c}");
}

#[test]
fn ssa_discards_unused_registers_and_folds_wrapping_constants() {
    // mov ecx,42; mov eax,-1; add eax,2; ret
    let d = decompile_x64(&[
        0xb9, 42, 0, 0, 0, 0xb8, 255, 255, 255, 255, 0x83, 0xc0, 2, 0xc3,
    ]);
    let s = d.ssa.unwrap();
    assert_eq!(s.values.len(), 1);
    assert!(s.eliminated >= 2);
    assert!(!d.pseudocode.contains("42"));
    assert_eq!(
        interpreter::run(&[(BASE, s)].into(), BASE, &[], &mut Default::default(), 0),
        1
    );
}

#[test]
fn ssa_retains_upper_bits_when_al_changes() {
    // mov eax,0x12ff; mov al,1; ret
    let d = decompile_x64(&[0xb8, 255, 0x12, 0, 0, 0xb0, 1, 0xc3]);
    let s = d.ssa.unwrap();
    assert_eq!(
        interpreter::run(&[(BASE, s)].into(), BASE, &[], &mut Default::default(), 0),
        0x1201
    );
}

#[test]
fn ssa_preserves_the_value_compared_before_an_overwrite() {
    // cmp edi,4; mov edi,17; jl lower; mov eax,3; ret; lower: mov eax,5; ret
    let d = decompile_x64(&[
        0x83, 0xff, 4, 0xbf, 17, 0, 0, 0, 0x7c, 6, 0xb8, 3, 0, 0, 0, 0xc3, 0xb8, 5, 0, 0, 0, 0xc3,
    ]);
    assert!(!d.pseudocode.contains("flags("));
    let s = d.ssa.unwrap();
    assert_eq!(
        s.values[s.inputs[0]].ty,
        uda_analysis::ssa::Type::Signed(32)
    );
    let programs = [(BASE, s)].into();
    for (x, want) in [(0, 5), (u64::MAX, 5), (4, 3), (100, 3)] {
        assert_eq!(
            interpreter::run(&programs, BASE, &[x], &mut Default::default(), 0),
            want
        );
    }
}

#[test]
fn ssa_entry_loop_uses_an_external_and_a_back_edge() {
    // sub edi,1; jne start; mov eax,edi; ret
    let d = decompile_x64(&[0x83, 0xef, 1, 0x75, 0xfb, 0x89, 0xf8, 0xc3]);
    let s = d.ssa.unwrap();
    let uda_analysis::ssa::Op::Phi(edges) = &s.values[s.blocks[0].phis[0]].op else {
        panic!()
    };
    assert_eq!(
        edges.iter().map(|e| e.predecessor).collect::<Vec<_>>(),
        [None, Some(BASE)]
    );
    assert_eq!(
        interpreter::run(&[(BASE, s)].into(), BASE, &[7], &mut Default::default(), 0),
        0
    );
}

#[test]
fn ssa_extracts_a_contained_subload_from_a_full_definition() {
    // mov [rsp-8],rdi; mov eax,[rsp-4]; ret
    let d = decompile_x64(&[0x48, 0x89, 0x7c, 0x24, 0xf8, 0x8b, 0x44, 0x24, 0xfc, 0xc3]);
    let s = d.ssa.unwrap();
    assert!(
        !s.values
            .iter()
            .any(|v| matches!(v.op, uda_analysis::ssa::Op::Store { .. }))
    );
    assert_eq!(d.rendering, uda_analysis::Rendering::Ssa);
    assert_eq!(
        interpreter::run(
            &[(BASE, s)].into(),
            BASE,
            &[0xabcdef0112345678],
            &mut Default::default(),
            0
        ),
        0xabcdef01
    );
}

#[test]
fn ssa_does_not_speculate_past_opaque_operations_or_incomplete_paths() {
    assert!(decompile_x64(&[0x0f, 0xa2, 0xc3]).ssa.is_none());
    assert!(decompile_x64(&[0x74, 0x40, 0xc3]).ssa.is_none());
    assert!(decompile_x64(&[0xff, 0xd0, 0xc3]).ssa.is_none());
}

#[test]
fn one_memory_read_supplies_both_result_and_flags() {
    // mov eax,esi; add eax,[rdi]; jne nonzero; mov eax,7; nonzero: ret
    let d = decompile_x64(&[0x89, 0xf0, 0x03, 0x07, 0x75, 0x05, 0xb8, 7, 0, 0, 0, 0xc3]);
    assert_eq!(
        d.pseudocode.matches("load32(").count(),
        1,
        "{}",
        d.pseudocode
    );
    let s = d.ssa.unwrap();
    let programs = [(BASE, s)].into();
    let mut mem = interpreter::Memory::new();
    interpreter::store(&mut mem, 0x1000, 32, 1);
    for (n, want) in [(5, 6), (u64::from(u32::MAX), 7)] {
        assert_eq!(
            interpreter::run(&programs, BASE, &[0x1000, n], &mut mem, 0),
            want
        );
    }
}

#[test]
fn partial_inputs_propagate_across_wrappers_without_claiming_a_full_signature() {
    // Two forwarding calls. The leaf reads edi before cpuid, then uses esi.
    // Only the first read is known to depend on an incoming value.
    let d = decompile_x64(&[
        0xe8, 1, 0, 0, 0, 0xc3, 0xe8, 1, 0, 0, 0, 0xc3, 0x89, 0xf8, 0x0f, 0xa2, 0x01, 0xf0, 0xc3,
    ]);
    assert_eq!(d.inputs, ["rdi"]);
    assert_eq!(d.rendering, uda_analysis::Rendering::PartialSsa);
    assert!(d.pseudocode.contains("(arg1, ...)"), "{}", d.pseudocode);
    assert_eq!(
        d.call_inputs[0].partial_reason,
        Some("forwarded uncertainty")
    );
    let call = &d.call_inputs[0];
    assert!(call.partial);
    let args = call.arguments.as_ref().unwrap();
    assert_eq!(args.len(), 1);
    assert_eq!(args[0].sources, [uda_analysis::Source::Entry]);
}

#[test]
fn unknown_input_list_does_not_become_an_empty_prototype() {
    let d = decompile_x64(&[0xe8, 1, 0, 0, 0, 0xc3, 0x0f, 0xa2, 0xc3]);
    assert!(d.call_inputs[0].partial);
    assert!(d.call_inputs[0].arguments.is_none());
    assert!(d.pseudocode.contains("(...)"));
}

#[test]
fn data_references_follow_pc_relative_addresses_and_respect_joins() {
    // ADRP x0, current page; ADD x0, x0, #64; RET
    let b = arm(&[0x90000000, 0x91010000, 0xd65f03c0]);
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    assert!(
        s.data_references(&s.graph(BASE).unwrap())
            .contains(&(BASE + 4, BASE + 64))
    );

    // The two paths load different RIP-relative addresses into rax.
    // At the join the memory operand has no single known address.
    let b = elf(
        62,
        &[
            0x74, 9, 0x48, 0x8d, 0x05, 0x20, 0, 0, 0, 0xeb, 7, 0x48, 0x8d, 0x05, 0, 0, 0, 0, 0x8b,
            0x00, 0xc3,
        ],
    );
    let image = Image::parse(&b).unwrap();
    let s = Session::new(&image).unwrap();
    assert_eq!(
        s.data_references(&s.graph(BASE).unwrap()),
        [(BASE + 2, BASE + 41), (BASE + 11, BASE + 18)]
    );
}

// Add a file-backed data section to the minimal ELF fixtures. Keep its VA
// independent of the file offset so incorrect file/VA conversions fail.
fn with_literals(mut elf: Vec<u8>, address: u64, data: &[u8]) -> Vec<u8> {
    elf.splice(192..192, [0; 64]);
    elf[60] = 4;
    elf[62] = 3;
    let text_offset = 320u64;
    elf[152..160].copy_from_slice(&text_offset.to_le_bytes());
    let off = elf.len() as u64;
    elf[192] = 7;
    elf[196] = 1;
    elf[200] = 2;
    elf[208..216].copy_from_slice(&address.to_le_bytes());
    elf[216..224].copy_from_slice(&off.to_le_bytes());
    elf[224..232].copy_from_slice(&(data.len() as u64).to_le_bytes());
    elf.extend_from_slice(data);
    let names = elf.len() as u64;
    elf[280..288].copy_from_slice(&names.to_le_bytes());
    elf[288] = 15;
    elf.extend_from_slice(b"\0.text\0.rodata\0");
    elf
}

#[test]
fn arm_page_offset_across_blocks_in_partial_register_call() {
    // ADRP x1; CBZ w2,join; NOP; join: ADD x1,x1,#2844; MOV w0,#0; BL; RET
    // The callee reads x0 and x1 before a barrier. More arguments may exist.
    let address = BASE + 0x1000 + 2844;
    let bytes = with_literals(
        arm(&[
            0xb0000001,
            0x34000042,
            0xd503201f,
            0x91000021 | (2844 << 10),
            0x52800000,
            0x94000002,
            0xd65f03c0,
            0x39400021,
            0x0b010000,
            0x9e42f440, // scvtf d0,x2,#3 (opaque)
            0xd65f03c0,
        ]),
        address - 6,
        b"Other\0Current identity is %d\0Next format %s\0",
    );
    let image = Image::parse(&bytes).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert_eq!(d.rendering, uda_analysis::Rendering::PartialSsa);
    assert!(
        d.pseudocode
            .contains(r#"(0, "Current identity is %d", ...)"#),
        "{}",
        d.pseudocode
    );
    assert!(d.call_inputs[0].partial);
    assert!(
        !d.pseudocode.contains("x1 + 2844") && !d.pseudocode.contains("x0 = 0;"),
        "{}",
        d.pseudocode
    );
    let args = d.call_inputs[0].arguments.as_ref().unwrap();
    assert_eq!(args[1].value, Some(address));
    assert_eq!(args[1].literal.as_ref().unwrap().address, address);
    assert!(!d.pseudocode.contains("Other") && !d.pseudocode.contains("Next format"));
}

#[test]
fn ssa_arguments_are_resolved_by_call_site_and_exact_offset() {
    let mut code = vec![];
    let data = b"prefix:hello \"world\"\n\0second /* text */ %s\0";
    let second = data.iter().position(|&b| b == 0).unwrap() + 1;
    // Two RIP-relative LEAs into different literals, both calling the same leaf.
    for offset in [7, second] {
        code.extend_from_slice(&[0x48, 0x8d, 0x3d]);
        let disp = (0x1000 + offset - code.len() - 4) as i32;
        code.extend_from_slice(&disp.to_le_bytes());
        code.push(0xe8);
        let call = (25 - code.len() - 4) as i32;
        code.extend_from_slice(&call.to_le_bytes());
    }
    code.extend_from_slice(&[0xc3, 0x0f, 0xb6, 0x07, 0xc3]);
    let b = with_literals(elf(62, &code), BASE + 0x1000, data);
    let image = Image::parse(&b).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert_eq!(d.rendering, uda_analysis::Rendering::Ssa);
    assert!(
        d.pseudocode.contains(r#"("hello \"world\"\n")"#),
        "{}",
        d.pseudocode
    );
    assert!(
        d.pseudocode.contains(r#"("second /* text */ %s")"#),
        "{}",
        d.pseudocode
    );
    assert_eq!(d.call_inputs[0].target, d.call_inputs[1].target);
    assert_eq!(
        d.call_inputs[1].arguments.as_ref().unwrap()[0].value,
        Some(BASE + 0x1000 + second as u64)
    );
}

#[test]
fn string_resolution_requires_agreement_and_respects_clobbers() {
    let data = b"left\0right\0";
    let a = (BASE + 0x1000) as u32;
    for same in [false, true] {
        // Two different predecessors write EDI. Zero extension supplies RDI.
        let mut code = vec![0x74, 7, 0xbf];
        code.extend(a.to_le_bytes());
        code.extend([0xeb, 5, 0xbf]);
        code.extend((if same { a } else { a + 5 }).to_le_bytes());
        code.extend([0xe8, 1, 0, 0, 0, 0xc3, 0x0f, 0xb6, 0x07, 0xc3]);
        let b = with_literals(elf(62, &code), a as u64, data);
        let image = Image::parse(&b).unwrap();
        let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
        assert_eq!(
            d.pseudocode.matches("\"left\"").count(),
            1,
            "{}",
            d.pseudocode
        );
        assert_eq!(d.pseudocode.contains("\"right\""), !same);
        assert_eq!(d.call_inputs.len(), 1);
        assert_eq!(
            d.call_inputs[0].branch_literals.len(),
            if same { 0 } else { 2 }
        );
        assert_eq!(
            d.call_inputs[0].arguments.as_ref().unwrap()[0]
                .literal
                .is_some(),
            same
        );
    }
    // A prior call clobbers RDI. CPUID is an opaque instruction.
    for barrier in [&[0xe8, 5, 0, 0, 0][..], &[0x0f, 0xa2][..]] {
        let mut code = vec![0xbf];
        code.extend(a.to_le_bytes());
        code.extend(barrier);
        code.extend([0xe8, 1, 0, 0, 0, 0xc3, 0x0f, 0xb6, 0x07, 0xc3]);
        let b = with_literals(elf(62, &code), a as u64, data);
        let image = Image::parse(&b).unwrap();
        let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
        assert!(!d.pseudocode.contains("\"left\""), "{}", d.pseudocode);
        assert!(
            d.call_inputs.last().unwrap().arguments.as_ref().unwrap()[0]
                .value
                .is_none()
        );
    }
}

#[test]
fn win64_wide_literal_requires_an_immutable_data_section() {
    let mut b = fixtures::pe();
    b.resize(1536, 0);
    b[134] = 2;
    b[209] = 0x30;
    // lea rcx, [rip + (...)]; call leaf; ret; leaf: movzx eax, word ptr [rcx]; ret
    let code = [
        0x48, 0x8d, 0x0d, 0xf9, 0x0f, 0, 0, 0xe8, 1, 0, 0, 0, 0xc3, 0x0f, 0xb7, 1, 0xc3,
    ];
    b[400] = code.len() as u8;
    b[512..512 + code.len()].copy_from_slice(&code);
    let data = b"F\0o\0r\0m\0a\0t\0 \0%\0d\0\0\0";
    let r = &mut b[432..472];
    r[..6].copy_from_slice(b".rdata");
    r[8] = data.len() as u8;
    r[13] = 0x20;
    r[17] = 2;
    r[21] = 4;
    r[36] = 0x40;
    b[1024..1024 + data.len()].copy_from_slice(data);
    for writable in [false, true] {
        b[471] = if writable { 0xc0 } else { 0x40 };
        let image = Image::parse(&b).unwrap();
        let s = Session::new(&image).unwrap();
        let d = s.decompile(s.resolve(None).unwrap()).unwrap();
        assert_eq!(
            d.pseudocode.contains(r#"(u"Format %d")"#),
            !writable,
            "{}",
            d.pseudocode
        );
    }
}

// Synthetic ARM64 function. Two arms write different stack values and
// construct x1 using ADRP/ADD, then share a single BL. A CCMP gates another BL.
fn message_graph(arm_store: u32, join_setup: u32, nzcv: u32) -> uda_analysis::Decompilation {
    let words = [
        0xd10103ff,
        0xa90157f6,
        0xa9024ff4,
        0xa9037bfd,
        0x9100c3fd,
        0xaa0003f3,
        0xb9400015,
        0xf9400414,
        0x7100043f,
        0x5400012b,
        0xaa1303e0,
        0x12800001,
        0x52800002,
        0x9400001c,
        0xa90057e0,
        0x90000001,
        0x91000021 | (2815 << 10),
        0x14000004,
        arm_store,
        0x90000001,
        0x91000021 | (2821 << 10),
        join_setup,
        0x9400000f,
        0x710016bf,
        0xfa400a80 | nzcv,
        0x540000c0,
        0xf90003f4,
        0x90000001,
        0x91000021 | (2844 << 10),
        0x52800000,
        0x94000007,
        0x52800000,
        0xa9437bfd,
        0xa9424ff4,
        0xa94157f6,
        0x910103ff,
        0xd65f03c0,
        0x39400021,
        0x0b010000,
        0x9e42f440, // scvtf d0,x2,#3 (opaque)
        0xd65f03c0,
        0x8b010000,
        0x8b020000,
        0xd65f03c0,
    ];
    let data = b"%s %d\0Current identity is %d\0Current asset id is %lld\0";
    let bytes = with_literals(arm(&words), BASE + 2815, data);
    let image = Image::parse(&bytes).unwrap();
    Session::new(&image).unwrap().decompile(BASE).unwrap()
}

#[test]
fn arm_shared_call_preserves_branch_literals_stack_writes_and_ccmp() {
    let d = message_graph(0xf90003f5, 0x52800000, 4);
    let text = &d.pseudocode;
    assert_eq!(d.rendering, uda_analysis::Rendering::PartialSsa);
    let (yes, no) = text.split_once("} else {").unwrap();
    assert!(
        yes.contains(r#"(0, "Current identity is %d", ...)"#) && !yes.contains("%s %d"),
        "{text}"
    );
    assert!(
        no.contains(r#"(0, "%s %d", ...)"#) && !no.contains("Current identity"),
        "{text}"
    );
    assert!(
        text.contains(r#"(0, "Current asset id is %lld", ...)"#),
        "{text}"
    );
    assert!(text.contains("(loaded == 5) && (loaded2 != 0)"), "{text}");
    assert!(!text.contains("flags(") && !text.contains("asm("));
    assert!(!text.contains("x1 + ") && !text.contains("x29 = "));
    assert!(yes.contains("store64(frame, loaded)") && no.contains("store64((frame + 8), loaded)"));
    assert_eq!(d.graph.calls.len(), 3);
    assert_eq!(d.call_inputs.len(), 3);
    let shared = &d.call_inputs[1];
    assert_eq!(shared.address, BASE + 22 * 4);
    assert_eq!(
        shared.branch_literals[&(BASE + 10 * 4)]["x1"].address,
        BASE + 2815
    );
    assert_eq!(
        shared.branch_literals[&(BASE + 18 * 4)]["x1"].address,
        BASE + 2821
    );
    assert!(shared.arguments.as_ref().unwrap()[1].literal.is_none());
    assert_eq!(
        text.matches(&format!(" {:#x} */", shared.address)).count(),
        2
    );
}

#[test]
fn shared_call_does_not_move_past_side_effects_or_hide_overlapping_saves() {
    // STR x21,[sp,#16] overlaps a saved register. STR x0,[sp] in the
    // shared block must remain sequenced before the call.
    let d = message_graph(0xf9000bf5, 0xf90003e0, 0);
    assert!(
        d.pseudocode.contains("store64((frame + 48), entry_x29)"),
        "{}",
        d.pseudocode
    );
    assert!(d.call_inputs[1].branch_literals.is_empty());
    assert!(
        d.pseudocode.contains("!(loaded == 5) || (loaded2 != 0)"),
        "{}",
        d.pseudocode
    );
    assert_eq!(
        d.pseudocode
            .matches(&format!("{:#x} */", d.call_inputs[1].address))
            .count(),
        1
    );
}

#[test]
fn ssa_shared_call_retains_a_single_result_at_the_join() {
    // cbz w0, other; adr x1, first; b join; other: adr x1, second
    // join: mov w0,#0; bl leaf; ret; leaf: ldrb w1,[x1]; add w0,w0,w1; ret
    let bytes = with_literals(
        arm(&[
            0x34000060,
            0x10000001 | ((0x3fc / 4) << 5),
            0x14000002,
            0x10000001 | ((0x3fc / 4) << 5),
            0x52800000,
            0x94000002,
            0xd65f03c0,
            0x39400021,
            0x0b010000,
            0xd65f03c0,
        ]),
        BASE + 0x400,
        b"message\0another\0",
    );
    let image = Image::parse(&bytes).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert_eq!(
        d.rendering,
        uda_analysis::Rendering::Ssa,
        "{}",
        d.pseudocode
    );
    assert_eq!(
        d.pseudocode.matches("result = ").count(),
        2,
        "{}",
        d.pseudocode
    );
    assert!(d.pseudocode.contains("return result;"));
    assert!(
        d.pseudocode.contains(r#"(0, "message")"#) && d.pseudocode.contains(r#"(0, "another")"#)
    );
    assert_eq!(d.graph.calls.len(), 1);
}

#[test]
fn arm_scalar_operations_preserve_full_width_and_sign() {
    // Hand-assembled scalar functions. The reference arithmetic below uses
    // Rust's native signed/unsigned casts, independently of the arm lifter.
    type Case = (u32, fn(u64, u64) -> u64);
    let cases: &[Case] = &[
        (0x93c14c00, |x, y| (x << 45) | (y >> 19)), // extr
        (0x9ac12c00, |x, y| x.rotate_right(y as u32)),
        (0xb3588820, |x, y| (x & !2047) | ((y >> 24) & 2047)), // bfxil
        (0xb3514020, |x, y| (x & ((1 << 47) - 1)) | (y << 47)), // bfi
        (0x93517000, |x, _| (((x << 35) as i64) >> 52) as u64), // sbfx
        (0x93714800, |x, _| ((((x << 45) as i64) >> 45) << 15) as u64), // sbfiz
        (0xd3741800, |x, _| (x & 127) << 12),                  // ubfiz
        (0x1ac12800, |x, y| {
            (x as i32).wrapping_shr(y as u32) as u32 as u64
        }),
        (0xaa210000, |x, y| x | !y),
        (0xca210000, |x, y| x ^ !y),
        (0x8a210000, |x, y| x & !y),
        (0x9b210000, |x, y| {
            x.wrapping_add(((x as i32 as i64) * (y as i32 as i64)) as u64)
        }),
        (0x9ba18000, |x, y| {
            x.wrapping_sub((x as u32 as u64) * (y as u32 as u64))
        }),
    ];
    let data = [
        0,
        1,
        31,
        32,
        63,
        64,
        0x8000_0000,
        0x8000_0000_0000_0000,
        0x1234_5678_9abc_def0,
        u64::MAX,
    ];
    for &(opcode, reference) in cases {
        let bytes = arm(&[opcode, 0xd65f03c0]);
        let image = Image::parse(&bytes).unwrap();
        let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
        assert!(d.graph.warnings.is_empty(), "{opcode:x} {}", d.pseudocode);
        let s = d.ssa.unwrap();
        let n = s.inputs.len();
        let programs = std::collections::BTreeMap::from([(BASE, s)]);
        for x in data {
            for y in data {
                let got = interpreter::run(
                    &programs,
                    BASE,
                    &[x, y][..n],
                    &mut interpreter::Memory::new(),
                    0,
                );
                assert_eq!(
                    got,
                    reference(x, y),
                    "{opcode:x} ({x:#x}, {y:#x}) {}",
                    d.pseudocode
                );
            }
        }
    }
}

#[test]
fn unrelated_barrier_after_a_call_does_not_poison_the_input_signature() {
    // First wrapper passes its first argument to the leaf. CPUID after
    // that call cannot read any of the original volatile argument values.
    let d = decompile_x64(&[
        0xe8, 1, 0, 0, 0, 0xc3, 0xe8, 3, 0, 0, 0, 0x0f, 0xa2, 0xc3, 0x89, 0xf8, 0xc3,
    ]);
    assert_eq!(d.inputs, ["rdi"]);
    assert!(!d.call_inputs[0].partial);
    assert_eq!(d.call_inputs[0].arguments.as_ref().unwrap().len(), 1);
    assert!(!d.pseudocode.contains("..."), "{}", d.pseudocode);
}
#[test]
fn missing_callee_is_unknown_even_when_address_is_direct() {
    let d = decompile_x64(&[0xe8, 0xff, 0, 0, 0, 0xc3]);
    assert!(d.call_inputs[0].partial && d.call_inputs[0].arguments.is_none());
    assert!(d.pseudocode.contains("(...)"));
}

#[test]
fn x64_reuses_only_matching_memory_versions() {
    // Store ESI and read it back through the same base.
    let exact = decompile_x64(&[0x89, 0x37, 0x8b, 0x07, 0xc3]);
    let s = exact.ssa.unwrap();
    assert_eq!(s.memory.forwarded_loads, 1);
    assert!(!exact.pseudocode.contains("load32("));
    let mut mem = interpreter::Memory::new();
    let programs = [(BASE, s)].into();
    let got = interpreter::run(&programs, BASE, &[0x2000, 0x1122334455667788], &mut mem, 0);
    assert_eq!(got, 0x55667788);
    assert_eq!(mem[&0x2003], 0x55);
    // A byte store inside an earlier dword prevents forwarding.
    let changed = decompile_x64(&[0x89, 0x37, 0xc6, 0x47, 0x01, 0xff, 0x8b, 0x07, 0xc3]);
    assert!(changed.pseudocode.contains("load32("));
    let programs = [(BASE, changed.ssa.unwrap())].into();
    assert_eq!(
        interpreter::run(&programs, BASE, &[0x2000, 0x11223344], &mut mem, 0),
        0x1122ff44
    );
}

#[test]
fn native_c_preserves_cet_frame_and_conditional_increment() {
    let bytes = elf(
        62,
        &[
            0xf3, 0x0f, 0x1e, 0xfa, 0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec, 0x10, 0x89, 0x7d,
            0xfc, 0x8b, 0x45, 0xfc, 0x83, 0xf8, 0x02, 0x75, 0x03, 0x83, 0xc0, 0x01, 0xc9, 0xc3,
        ],
    );
    let image = Image::parse(&bytes).unwrap();
    let r = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let c = r.c_source().unwrap();
    assert!(
        c.contains("if (") && c.contains("return ") && c.contains("var_4"),
        "{c}"
    );
}

#[test]
fn native_c_keeps_double_pointer_evidence_and_byte_load() {
    let bytes = elf(62, &[0x48, 0x8b, 0x07, 0x0f, 0xb6, 0x40, 0x07, 0xc3]);
    let image = Image::parse(&bytes).unwrap();
    let r = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let c = r.c_source().unwrap();
    assert_eq!(r.parameter_types()["rdi"], "ptr<ptr<bits8>>");
    assert!(c.contains("unsigned char * *") && c.contains("7"), "{c}");
}

#[test]
fn pointer_width_flows_through_two_callers() {
    // Two forwarding wrappers followed by a byte read through a pointer.
    let bytes = elf(
        62,
        &[
            0xe8, 1, 0, 0, 0, 0xc3, 0xe8, 1, 0, 0, 0, 0xc3, 0x0f, 0xb6, 0x07, 0xc3,
        ],
    );
    let image = Image::parse(&bytes).unwrap();
    let r = Session::new(&image).unwrap().decompile(BASE).unwrap();
    assert_eq!(
        r.parameter_types()["rdi"],
        "ptr<bits8>",
        "{}",
        r.typed_listing()
    );
}

// The executable below contains only source generated from fixed synthetic
// fixtures in this test. Never compile or run benchmark inputs here.
#[test]
fn exported_arithmetic_matches_reference_at_word_boundaries() {
    use std::{fs, process::Command};
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("arithmetic.c");
    let exe = tmp.path().join("arithmetic");
    let fixtures = [
        (
            elf(
                62,
                &[
                    0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec, 0x10, 0x89, 0x7d, 0xfc, 0x8b, 0x45,
                    0xfc, 0x83, 0xf8, 2, 0x75, 3, 0x83, 0xc0, 1, 0xc9, 0xc3,
                ],
            ),
            "x + (x == 2u)",
        ),
        (arm(&[0x11000400, 0xd65f03c0]), "x + 1u"),
        (elf(62, &[0x89, 0xf8, 0x83, 0xc0, 1, 0xc3]), "x + 1u"),
    ];
    for (bytes, expected) in fixtures {
        let image = Image::parse(&bytes).unwrap();
        let c = Session::new(&image)
            .unwrap()
            .decompile(BASE)
            .unwrap()
            .c_source()
            .unwrap();
        let driver = format!(
            r#"
int main(void) {{
    for (unsigned i=0; i<65536; ++i) {{
        unsigned values[]={{i, ~i, i^0x80000000u, i*2654435761u}};
        for(unsigned k=0; k<4; ++k) {{
            unsigned x=values[k];
            if ((unsigned)entry_401000(x) != ({expected})) return 1;
        }}
    }}
    return 0;
}}
"#
        );
        fs::write(&src, format!("{c}\n{driver}")).unwrap();
        for opt in ["-O0", "-O2"] {
            assert!(
                Command::new("cc")
                    .args(["-std=gnu11", opt])
                    .arg(&src)
                    .arg("-o")
                    .arg(&exe)
                    .status()
                    .unwrap()
                    .success(),
                "{c}"
            );
            assert!(Command::new(&exe).status().unwrap().success(), "{c}");
        }
    }
}

#[test]
fn floating_ssa_preserves_joins_and_comparison_snapshots() {
    let run = |words: &[u32]| {
        let bytes = arm(words);
        let image = Image::parse(&bytes).unwrap();
        let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
        assert_eq!(d.rendering, uda_analysis::Rendering::FloatingSsa);
        assert_eq!(d.inputs, ["v0", "v1"]);
        let dump = d.ssa_listing().unwrap();
        if d.pseudocode.contains("joined") {
            assert!(dump.contains(" = phi("), "{dump}");
        }
        d.c_source().unwrap()
    };
    // The two arms write different versions of s2, then square the join.
    let diamond = run(&[
        0x1e212000, 0x54000064, 0x1e213802, 0x14000002, 0x1e212802, 0x1e220840, 0xd65f03c0,
    ]);
    for fragment in [
        "input0 < input1",
        "input0 - input1",
        "input0 + input1",
        "joined1 * joined1",
    ] {
        assert_eq!(diamond.matches(fragment).count(), 1, "{diamond}");
    }
    // fcmp s0,s1; fneg s0,s0; fcsel s0,s0,s1,mi; ret.
    let snapshot = run(&[0x1e212000, 0x1e214000, 0x1e214c00, 0xd65f03c0]);
    assert!(
        snapshot.contains("input0 < input1 ? (-input0) : input1"),
        "{snapshot}"
    );
    let nested = run(&[
        0x1e2e1002, 0x1e202008, 0x54000064, 0x1e223800, 0x14000002, 0x1e222800, 0x1e223821,
        0x1e202028, 0x54ffff2c, 0xd65f03c0,
    ]);
    assert!(
        nested.contains("while (") && nested.contains("if (") && !nested.contains("goto "),
        "{nested}"
    );
}

#[test]
fn packed_consumer_prevents_scalar_ssa_eliminating_upper_lanes() {
    // mulss xmm0,xmm1; addps xmm0,xmm1; ret.
    let d = decompile_x64(&[0xf3, 0x0f, 0x59, 0xc1, 0x0f, 0x58, 0xc1, 0xc3]);
    assert_ne!(d.rendering, uda_analysis::Rendering::FloatingSsa);
    assert!(
        d.pseudocode.contains("fp_merge32(") && d.pseudocode.contains("fp_add4x32("),
        "{}",
        d.pseudocode
    );
}

#[test]
fn float_live_in_from_later_address_has_no_dangling_temporary() {
    // b producer; use: fadd s0,s0,s1; ret; producer: fmov s1,#1.0; b use
    let bytes = arm(&[0x14000003, 0x1e212800, 0xd65f03c0, 0x1e2e1001, 0x17fffffd]);
    let image = Image::parse(&bytes).unwrap();
    let d = Session::new(&image).unwrap().decompile(BASE).unwrap();
    let c = d.c_source().unwrap();
    assert!(c.contains("return (input0 + 1.0f);"), "{c}");
}
