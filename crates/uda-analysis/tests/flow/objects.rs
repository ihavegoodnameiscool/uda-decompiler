use super::*;

fn objects(legacy: bool, stripped: bool) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("objects.dylib");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/objects.cpp");
    assert!(
        Command::new("clang++")
            .args([
                "-O2",
                "-arch",
                "arm64",
                "-dynamiclib",
                "-fno-rtti",
                "-fno-exceptions"
            ])
            .arg(if legacy {
                "-Wl,-no_fixup_chains"
            } else {
                "-Wl,-fixup_chains"
            })
            .args(if stripped {
                vec![
                    "-Wl,-exported_symbol,_run",
                    "-Wl,-exported_symbol,_evaluate",
                    "-Wl,-exported_symbol,_create",
                ]
            } else {
                vec![]
            })
            .arg(path)
            .arg("-o")
            .arg(&out)
            .status()
            .unwrap()
            .success()
    );
    if stripped {
        assert!(
            Command::new("strip")
                .arg("-x")
                .arg(&out)
                .status()
                .unwrap()
                .success()
        );
    }
    fs::read(out).unwrap()
}

#[test]
fn construction_factory_and_read_only_reuse_preserve_receivers() {
    for legacy in [false, true] {
        let bytes = objects(legacy, false);
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let addr = |n| s.resolve(Some(n)).unwrap();
        let method = addr("Item::score");
        let entry = addr("_evaluate");
        let factory = s.decompile(addr("_create")).unwrap();
        assert!(
            factory.pseudocode.contains("Item *_create("),
            "{}",
            factory.pseudocode
        );
        assert!(factory.call_inputs.iter().all(|c| !c.partial));
        let d = s.decompile(method).unwrap();
        assert!(
            d.pseudocode.contains("Item *this")
                && d.pseudocode.contains("this->field_8")
                && d.pseudocode.contains("this->field_10"),
            "{}",
            d.pseudocode
        );
        let record = d.ssa.unwrap().records.into_values().next().unwrap();
        assert!(record.table.is_some());
        assert_eq!(
            record
                .fields
                .iter()
                .map(|f| (f.offset, f.bits))
                .collect::<Vec<_>>(),
            [(0, 64), (8, 64), (16, 32)]
        );
        for root in ["_run", "_local", "_twice"] {
            let tr = s.trace(addr(root), 6, 32, false).unwrap();
            let edges: Vec<_> = tr.edges.iter().filter(|e| e.caller == entry).collect();
            assert_eq!(edges.len(), 1, "{root} {edges:?}");
            assert_eq!(edges[0].target, Some(method));
            let d = s.decompile_in_trace(&tr, entry).unwrap();
            assert!(
                d.pseudocode.contains("Item *arg1")
                    && d.pseudocode.contains("Item::score(arg1, arg2)"),
                "{}",
                d.pseudocode
            );
            let caller = s.decompile(addr(root)).unwrap();
            assert!(
                caller
                    .call_inputs
                    .iter()
                    .filter(|c| c.target == Some(entry))
                    .all(|c| !c.partial),
                "{}",
                caller.pseudocode
            );
            if root == "_run" {
                assert_eq!(caller.ssa.unwrap().result, Type::Bits(64));
            }
        }
        for root in ["_choose", "_changed"] {
            let tr = s.trace(addr(root), 6, 32, false).unwrap();
            let d = s.decompile_in_trace(&tr, entry).unwrap();
            assert!(d.call_inputs[0].target.is_none(), "{}", d.pseudocode);
        }
        let generic = s.decompile(entry).unwrap();
        assert!(generic.call_inputs[0].target.is_none());
        assert!(!generic.pseudocode.contains("Item"));
    }
}

#[test]
fn field_views_survive_wrappers_and_preserve_execution() {
    let bytes = objects(false, false);
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let addr = |n| s.resolve(Some(n)).unwrap();
    let mut code = BTreeMap::new();
    let mut layouts = std::collections::BTreeSet::new();
    for name in ["_sum", "_hop", "_write_read", "_identity", "_roundtrip"] {
        let d = s.decompile(addr(name)).unwrap();
        let body = d.ssa.unwrap();
        if name != "_identity" {
            let rec = &body.records[&body.inputs[0]];
            layouts.insert(rec.name.clone());
            assert_eq!(rec.fields.len(), 3);
            if name == "_write_read" {
                assert!(rec.fields[0].written && rec.fields[0].read);
            }
        }
        match name {
            "_sum" => assert!(
                d.pseudocode.contains("arg1->field_10") && d.pseudocode.contains("[arg2]"),
                "{}",
                d.pseudocode
            ),
            "_write_read" => assert!(d.pseudocode.contains("arg1->field_0 = arg2;")),
            "_roundtrip" => assert!(body.records.len() >= 2),
            _ => {}
        }
        code.insert(addr(name), body);
    }
    assert_eq!(layouts.len(), 1);
    let mut mem = BTreeMap::new();
    for n in 0u64..64 {
        let value = n.wrapping_mul(0xfedcba98abcdef01);
        let count = (n.wrapping_mul(0x12345678)) & 0xffff_ffff;
        interpreter::store(&mut mem, 0x1000, 64, value);
        interpreter::store(&mut mem, 0x1008, 32, count);
        interpreter::store(&mut mem, 0x1010, 64, 0x2000);
        interpreter::store(&mut mem, 0x2000, 64, 33);
        interpreter::store(&mut mem, 0x2008, 64, n);
        for name in ["_sum", "_roundtrip", "_hop"] {
            let got = interpreter::run(&code, addr(name), &[0x1000, 1], &mut mem, 0);
            assert_eq!(
                got,
                value
                    .wrapping_add(count)
                    .wrapping_add(n)
                    .wrapping_add(u64::from(name == "_hop"))
            );
        }
        let got = interpreter::run(&code, addr("_write_read"), &[0x1000, n], &mut mem, 0);
        assert_eq!(got, n + count + 34);
        assert_eq!(
            interpreter::run(&code, addr("_sum"), &[0x1000, 0], &mut mem, 0),
            n + count + 33
        );
    }
}

#[test]
fn overlapping_fields_and_arrays_are_not_structures() {
    let bytes = compile(
        r#"
.text
.globl _mixed
_mixed:
    ldr x8,[x0]
    ldr w9,[x0,#4]
    ldr w10,[x0,#8]
    add x0,x8,x9
    add x0,x0,x10
    ret
.globl _array
_array:
    ldp x8,x9,[x0]
    add x0,x8,x9
    ret
.globl _valid
_valid:
    ldr x8,[x0]
    ldr w9,[x0,#8]
    add x0,x8,x9
    ret
.globl _conflict
_conflict:
    str w1,[x0,#4]
    b _valid
.globl _forward
_forward:
    mov x0,x1
    b _valid
.globl _either
_either:
    ldr x8,[x0]
    ldr w9,[x0,#8]
    cmp x8,x9
    b.eq Lscalar
    ret
Lscalar:
    mov x0,#9
    ret
"#,
        "arm64",
    );
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let body = |name| s.decompile(s.resolve(Some(name)).unwrap()).unwrap();
    for name in ["_array", "_mixed", "_conflict"] {
        let d = body(name);
        assert!(d.ssa.unwrap().records.is_empty(), "{}", d.pseudocode);
    }
    let either = body("_either").ssa.unwrap();
    assert!(either.result_record.is_none());
    assert!(either.records.contains_key(&either.inputs[0]));
    for name in ["_valid", "_forward"] {
        let d = body(name);
        assert!(d.pseudocode.contains("record_"), "{}", d.pseudocode);
    }
}

#[test]
fn stripped_dispatch_uses_addresses_without_inventing_class_names() {
    let bytes = objects(false, true);
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let addr = |n| s.resolve(Some(n)).unwrap();
    let root = addr("_run");
    let generic = addr("_evaluate");
    let tr = s.trace(root, 6, 32, false).unwrap();
    let method = tr
        .edges
        .iter()
        .find(|e| e.caller == generic)
        .unwrap()
        .target
        .unwrap();
    let call = s.decompile_in_trace(&tr, generic).unwrap();
    assert!(call.pseudocode.contains("object_") && !call.pseudocode.contains("Item"));
    assert_eq!(call.call_inputs[0].target, Some(method));
    assert!(
        s.decompile(generic).unwrap().call_inputs[0]
            .target
            .is_none()
    );
    let body = s.decompile_in_trace(&tr, method).unwrap();
    let code = BTreeMap::from([(method, body.ssa.unwrap()), (generic, call.ssa.unwrap())]);
    let mut mem = BTreeMap::new();
    interpreter::store(&mut mem, 0x1000, 64, 0x2000);
    interpreter::store(&mut mem, 0x2000, 64, method);
    for i in 0u64..64 {
        let weight = i.wrapping_mul(0x12345678abcdef01);
        interpreter::store(&mut mem, 0x1008, 64, weight);
        interpreter::store(&mut mem, 0x1010, 32, i);
        let got = interpreter::run(&code, generic, &[0x1000, i], &mut mem, 0);
        assert_eq!(got, weight.wrapping_mul(i).wrapping_add(i + 2));
    }
}

#[test]
fn callback_namespaces_are_not_classes() {
    let bytes = objects(false, false);
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let d = s
        .decompile(s.resolve(Some("Helpers::adjust")).unwrap())
        .unwrap();
    assert!(
        !d.pseudocode.contains("this") && !d.pseudocode.contains("vtable"),
        "{}",
        d.pseudocode
    );
    assert!(d.ssa.unwrap().records.is_empty());
}

#[test]
fn scalar_evidence_respects_register_moves_and_disagreement() {
    let bytes = compile(
        r#"
.text
.globl _signed
_signed:
 sdiv x0,x0,x1
 ret
.globl _unsigned
_unsigned:
 udiv x0,x0,x1
 ret
.globl _first
_first:
 mov x0,x2
 b _signed
.globl _second
_second:
 mov x2,x3
 b _first
.globl _conflicting
_conflicting:
 mov x0,x2
 cbz x3, Lunsigned
 b _signed
Lunsigned:
 b _unsigned
"#,
        "arm64",
    );
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let body = |n| {
        s.decompile(s.resolve(Some(n)).unwrap())
            .unwrap()
            .ssa
            .unwrap()
    };
    let signed = body("_second");
    assert_eq!(signed.result, Type::Signed(64));
    assert!(
        signed
            .inputs
            .iter()
            .all(|&id| signed.values[id].ty == Type::Signed(64))
    );
    let mixed = body("_conflicting");
    assert_eq!(mixed.result, Type::Bits(64));
    assert!(
        mixed
            .inputs
            .iter()
            .all(|&id| mixed.values[id].ty == Type::Bits(64))
    );
}

#[test]
fn local_table_install_requires_agreement_on_every_path() {
    let source = r#"
.text
.globl _target
_target:
    add x0,x1,#1
    ret
.globl _local_table
_local_table:
    adrp x8,Ltable@PAGE
    add x8,x8,Ltable@PAGEOFF
    str x8,[x0]
    cbz x1,Ljoin
    str x8,[x0]
Ljoin:
    ldr x9,[x0]
    ldr x9,[x9]
    br x9
.section __DATA_CONST,__const
.p2align 3
Ltable:
    .quad _target
"#;
    for (code, ok) in [
        (source.to_owned(), true),
        (
            source.replace("str x8,[x0]\nLjoin", "str w2,[x0,#4]\nLjoin"),
            false,
        ),
        (
            source.replace("str x8,[x0]\nLjoin", "str x8,[x2]\nLjoin"),
            false,
        ),
    ] {
        let bytes = compile(&code, "arm64");
        let image = Image::parse(&bytes).unwrap();
        let s = Session::new(&image).unwrap();
        let g = s.graph(s.resolve(Some("_local_table")).unwrap()).unwrap();
        let target = s.resolve(Some("_target")).unwrap();
        assert_eq!(
            g.calls
                .iter()
                .any(|c| c.target == Some(target) && c.inferred),
            ok,
            "{g:?}"
        );
    }
}

#[test]
fn nested_fields_cross_wrappers_without_moving_reads_across_stores() {
    let src = r#"
.text
.globl _inspect
_inspect:
    ldr w8,[x0]
    ldr x9,[x0,#24]
    ldr w10,[x9,#16]
    add w0,w8,w10
    ret
.globl _wrapper
_wrapper:
    b _inspect
.globl _outer
_outer:
    stp x20,x19,[sp,#-32]!
    stp x29,x30,[sp,#16]
    add x29,sp,#16
    mov x19,x0
    bl _wrapper
    ldr x9,[x19,#24]
    ldr x0,[x9,#8]
    ldp x29,x30,[sp,#16]
    ldp x20,x19,[sp],#32
    ret
.globl _both
_both:
    ldr w8,[x0]
    ldr x9,[x0,#24]
    ldr x10,[x9,#8]
    ldr w11,[x9,#16]
    add x0,x10,x11
    add x0,x0,x8
    ret
"#;
    let d = signature_case(src, "_outer");
    assert!(
        d.pseudocode.contains("arg1->field_18->field_8"),
        "{}",
        d.pseudocode
    );
    let both = signature_case(src, "_both");
    assert_eq!(
        both.pseudocode.matches("arg1->field_18").count(),
        1,
        "{}",
        both.pseudocode
    );
    assert!(
        both.pseudocode.contains("->field_10"),
        "{}",
        both.pseudocode
    );
    let conflict = src.replace("ldr w10,[x9,#16]", "ldr w10,[x9,#12]");
    assert!(
        !signature_case(&conflict, "_outer")
            .pseudocode
            .contains("->field_18->")
    );
    let barrier = src.replace("ldr x0,[x9,#8]", "str xzr,[x19,#24]\n ldr x0,[x9,#8]");
    let d = signature_case(&barrier, "_outer");
    assert!(!d.pseudocode.contains("->field_18->"), "{}", d.pseudocode);
}

#[test]
fn nonvirtual_method_with_indexed_records() {
    let bytes = objects(false, false);
    let image = Image::parse(&bytes).unwrap();
    let s = Session::new(&image).unwrap();
    let a = s.resolve(Some("Inventory::lookup")).unwrap();
    let d = s.decompile(a).unwrap();
    for text in [
        "Inventory *this",
        "this->field_8",
        "child->field_0",
        "&child2->field_0[arg2]",
        "element->field_8",
    ] {
        assert!(d.pseudocode.contains(text), "{}", d.pseudocode);
    }
    let body = d.ssa.unwrap();
    assert_eq!(
        body.records
            .values()
            .filter(|r| r.stride == Some(16))
            .count(),
        2
    );
    let code = BTreeMap::from([(a, body)]);
    let mut mem = BTreeMap::new();
    for (addr, width, value) in [
        (0x1008, 64, 0x2000),
        (0x1010, 32, 3),
        (0x2000, 64, 0x3000),
        (0x2008, 32, 5),
        (0x3000, 64, 0x4000),
        (0x3008, 32, 7),
    ] {
        interpreter::store(&mut mem, addr, width, value);
    }
    for i in 0..32 {
        interpreter::store(&mut mem, 0x4000 + i * 16, 64, 100 * i);
        interpreter::store(&mut mem, 0x4008 + i * 16, 32, i + 1);
    }
    for i in 0..32 {
        assert_eq!(
            interpreter::run(&code, a, &[0x1000, i], &mut mem, 0),
            101 * i + 16
        );
    }
}

#[test]
fn indexed_records_require_compatible_strides_and_fields() {
    let src = r#"
.text
.globl _rows
_rows:
    add x8,x0,x1,lsl #4
    ldr x9,[x8]
    str w3,[x8,#8]
    add x10,x0,x2,lsl #4
    ldr w11,[x10,#8]
    add x0,x9,x11
    ret
"#;
    let d = signature_case(src, "_rows");
    assert!(
        d.pseudocode.contains("&arg1[arg2]")
            && d.pseudocode.contains("->field_8 = ")
            && d.pseudocode.contains("arg1[arg3].field_8"),
        "{}",
        d.pseudocode
    );
    for bad in [
        src.replace("x2,lsl #4", "x2,lsl #5"),
        src.replace("#8]", "#4]"),
        src.replace("#8]", "#16]"),
        src.replace("ldr x9", "ldr w9"),
    ] {
        let d = signature_case(&bad, "_rows");
        assert!(
            d.ssa.unwrap().records.values().all(|r| r.stride.is_none()),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn nested_layouts_cross_direct_calls_at_three_offsets() {
    let src = r#"
.text
.globl _leaf
_leaf:
    ldr w9,[x0,#8]
    ldr x10,[x0]
    ldr w11,[x10,#8]
    add x0,x9,x11
    ret
.globl _root
_root:
    stp x29,x30,[sp,#-32]!
    str x19,[sp,#16]
    ldr w8,[x0,#8]
    ldr x9,[x0]
    ldr w10,[x9,#8]
    ldr x0,[x9]
    ldr x19,[x0]
    bl _leaf
    ldr x9,[x19]
    add x0,x0,x9
    ldr x19,[sp,#16]
    ldp x29,x30,[sp],#32
    ret
"#;
    let d = signature_case(src, "_root");
    assert!(
        d.pseudocode.matches("->field_0").count() >= 4,
        "{}",
        d.pseudocode
    );
    let conflict = src.replace("[x10,#8]", "[x10,#4]");
    let bad = signature_case(&conflict, "_root");
    assert!(
        bad.pseudocode.matches("->field_0").count() < 4,
        "{}",
        bad.pseudocode
    );
}

#[test]
fn separate_stride_keeps_the_index_width() {
    let src = r#".text
.globl _rows
_rows:
    lsl x9,x1,#4
    add x8,x0,x9
    ldr x10,[x8]
    ldr w11,[x8,#8]
    add x0,x10,x11
    ret
"#;
    let d = signature_case(src, "_rows");
    assert!(d.pseudocode.contains("&arg1[arg2]"), "{}", d.pseudocode);
    let d = signature_case(&src.replace("lsl x9,x1", "lsl w9,w1"), "_rows");
    assert!(!d.pseudocode.contains("&arg1[arg2]"), "{}", d.pseudocode);
}

#[test]
fn deep_layout_needs_a_complete_chain_of_compatible_fields() {
    let src = format!(
        ".text\n.globl _path\n_path:\n {} ldr w0,[x0,#8]\n ret",
        "ldr w9,[x0,#8]\n ldr x0,[x0]\n ".repeat(6)
    );
    let d = signature_case(&src, "_path");
    assert!(
        d.pseudocode.matches("->field_0").count() >= 5,
        "{}",
        d.pseudocode
    );
    let bad = signature_case(&src.replacen("ldr x0", "ldr w0", 1), "_path");
    assert!(
        bad.pseudocode.matches("->field_0").count() < 5,
        "{}",
        bad.pseudocode
    );
}

#[test]
fn nullable_record_select_excludes_arbitrary_fallbacks() {
    let src = " .text\n.globl _test\n_test:\n ldr w8,[x0,#8]\n ldr x9,[x0]\n cmp w8,#0\n csel x0,x0,xzr,ne\n ret";
    for (other, expected) in [("xzr", true), ("x1", false)] {
        let d = signature_case(&src.replace("xzr", other), "_test");
        let s = d.ssa.as_ref().unwrap();
        assert_eq!(s.result_record.is_some(), expected, "{}", d.pseudocode);
        assert_eq!(
            s.records.len() >= 2,
            expected,
            "{} {:?}",
            d.pseudocode,
            s.records
        );
    }
}

#[test]
fn itanium_hierarchies_distinguish_repeated_and_virtual_bases() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("classes.dylib");
    let src =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/inheritance.cpp");
    for (flag, fixups, stripped) in [
        ("-frtti", "-Wl,-fixup_chains", false),
        ("-frtti", "-Wl,-fixup_chains", true),
        ("-frtti", "-Wl,-no_fixup_chains", false),
        ("-fno-rtti", "-Wl,-fixup_chains", false),
    ] {
        assert!(
            Command::new("clang++")
                .args(["-arch", "arm64", "-O2", "-dynamiclib", fixups, flag])
                .args(stripped.then_some("-Wl,-exported_symbol,__ZN4Both1fEv"))
                .arg(&src)
                .arg("-o")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        if stripped {
            assert!(
                Command::new("strip")
                    .arg("-x")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let data = fs::read(&path).unwrap();
        let image = Image::parse(&data).unwrap();
        let session = Session::new(&image).unwrap();
        let classes = session.classes();
        if flag == "-fno-rtti" {
            assert!(classes.is_empty());
            continue;
        }
        let class = |name: &str| classes.values().find(|c| c.name == name).unwrap();
        let both = class("Both");
        assert!(both.diamond);
        assert_eq!(
            both.bases
                .iter()
                .map(|b| (&*b.name, b.offset))
                .collect::<Vec<_>>(),
            [("Left", Some(0)), ("Right", Some(8))]
        );
        assert_eq!(class("Left").tables.len(), 2);
        assert_eq!(class("Left").bases[0].virtual_slot, Some(-24));
        assert_eq!(
            both.tables
                .iter()
                .map(|t| t.subobject_offset)
                .collect::<Vec<_>>(),
            [0, 8, 16]
        );
        assert_eq!(
            both.subobjects
                .as_ref()
                .unwrap()
                .iter()
                .filter(|b| b.name == "Root")
                .map(|b| (b.offset, b.virtual_base))
                .collect::<Vec<_>>(),
            [(16, true)]
        );
        let repeated = class("Repeat");
        assert!(repeated.repeated_base);
        assert_eq!(
            repeated
                .subobjects
                .as_ref()
                .unwrap()
                .iter()
                .filter(|b| b.name == "Root")
                .map(|b| b.offset)
                .collect::<Vec<_>>(),
            [0, 16]
        );
        assert!(!class("Private").bases[0].public);
        assert_eq!(class("Simple").bases[0].offset, Some(0));
        if stripped {
            continue;
        }
        let method = session
            .decompile(class("Private").tables[0].methods[0])
            .unwrap();
        assert!(
            method.pseudocode.contains("matches Root::field_8")
                && method.pseudocode.contains("->Root::field_8"),
            "{}",
            method.pseudocode
        );
        assert!(
            method
                .pseudocode
                .contains("Private inherits non-public Root"),
            "{}",
            method.pseudocode
        );
    }
}

#[test]
fn pointer_views_are_offset_sensitive_and_survive_argument_renaming() {
    let src = ".text
.globl _deep
_deep:
 ldr x8,[x0]
 ldr x9,[x8]
 ldr w0,[x9,#4]
 ret
.globl _relay
_relay:
 mov x0,x1
 b _deep";
    let d = signature_case(src, "_relay");
    assert!(
        d.pseudocode.contains("ptr<ptr<ptr<bits32>>> indirect2"),
        "{}",
        d.pseudocode
    );
    let off = signature_case(&src.replace("[x0]", "[x0,#8]"), "_relay");
    assert!(!off.pseudocode.contains("ptr<ptr"), "{}", off.pseudocode);
    let conflicting = signature_case(
        &src.replace("ldr x8,[x0]", "str x2,[x0]\n ldr x8,[x0]"),
        "_relay",
    );
    assert!(
        !conflicting.pseudocode.contains("ptr<ptr"),
        "{}",
        conflicting.pseudocode
    );
}

#[test]
fn same_start_overlays_do_not_invent_a_struct_or_erase_raw_widths() {
    let src = ".text\n.globl _views\n_views:\n ldr x8,[x0]\n ldr w9,[x0]\n add x0,x8,x9\n ret";
    let d = signature_case(src, "_views");
    let s = d.ssa.unwrap();
    assert!(s.records.is_empty());
    assert_eq!(s.views[&s.inputs[0]].overlays[&0], [32, 64]);
    assert!(
        d.pseudocode.contains("possible union")
            && d.pseudocode.contains("load32(")
            && d.pseudocode.contains("load64("),
        "{}",
        d.pseudocode
    );
    let shifted = signature_case(&src.replace("ldr w9,[x0]", "ldr w9,[x0,#4]"), "_views");
    assert!(!shifted.pseudocode.contains("possible union"));
}

#[test]
fn bounded_offsets_require_a_proven_base_and_an_independent_small_range() {
    let src = ".text\n.globl _read\n_read:\n and x8,x1,#56\n ldr x0,[x0,x8]\n ret";
    for (expr, positive) in [
        ("and x8,x1,#56", true),
        ("mov x8,x1", false),
        ("and x8,x1,#0xffff", false),
    ] {
        let d = signature_case(&src.replace("and x8,x1,#56", expr), "_read");
        let s = d.ssa.unwrap();
        assert_eq!(
            matches!(s.values[s.inputs[0]].ty, Type::Pointer { .. }),
            positive,
            "{}",
            d.pseudocode
        );
        assert!(!matches!(s.values[s.inputs[1]].ty, Type::Pointer { .. }));
    }
}

#[test]
fn uniform_elements_scale_byte_offsets_and_preserve_stores() {
    let src = ".text
.globl _slots
_slots:
 ldr w8,[x0]
 ldr w9,[x0,#8]
 add w8,w8,w9
 str w8,[x0,#20]
 ret";
    let d = signature_case(src, "_slots");
    for text in ["arg1[0]", "arg1[2]", "arg1[5] ="] {
        assert!(d.pseudocode.contains(text), "{}", d.pseudocode);
    }
    let mixed = signature_case(&src.replace("ldr w9", "ldr x9"), "_slots");
    assert!(!mixed.pseudocode.contains("arg1["), "{}", mixed.pseudocode);
}

#[test]
fn arithmetic_shift_is_signed_evidence_only_for_its_data_operand() {
    for (op, signed) in [("asr", true), ("lsr", false)] {
        let src = format!(".text\n.globl _shift\n_shift:\n {op} x0,x0,#3\n ret");
        let d = signature_case(&src, "_shift");
        let s = d.ssa.unwrap();
        assert_eq!(
            matches!(s.values[s.inputs[0]].ty, Type::Signed(64)),
            signed,
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn bounded_uniform_records_require_independent_aligned_fields() {
    let src = ".text
.globl _rows
_rows:
 and x8,x1,#7
 add x9,x0,x8,lsl #5
 ldr x10,[x9,#8]
 str x2,[x9,#24]
 add x0,x10,x2
 ret";
    for good in [
        src.to_string(),
        src.replace("x1,#7", "x1,#224").replace(",lsl #5", ""),
    ] {
        let d = signature_case(&good, "_rows");
        let s = d.ssa.unwrap();
        assert_eq!(s.records[&s.inputs[0]].stride, Some(32), "{}", d.pseudocode);
        assert!(
            d.pseudocode.contains("element->field_18 =") && d.pseudocode.contains("&arg1["),
            "{}",
            d.pseudocode
        );
        assert!(!matches!(s.values[s.inputs[1]].ty, Type::Pointer { .. }));
    }
    for bad in [
        src.replace("#24", "#32"),
        src.replace("#24", "#12"),
        src.replace("x1,#7", "x0,#7"),
        src.replace("#24", "#8"),
    ] {
        let d = signature_case(&bad, "_rows");
        assert!(
            d.ssa.unwrap().records.values().all(|r| r.stride.is_none()),
            "{}",
            d.pseudocode
        );
    }
}

#[test]
fn loop_offset_preserves_width_and_direction() {
    let src = ".text
.globl _walk
_walk:
 lsl x8,x1,#2
 sub x9,x0,#4
 mov x10,#0
1:
 ldr w11,[x9,x8]
 add x10,x10,x11
 subs x8,x8,#4
 b.ne 1b
 mov x0,x10
 ret";
    let d = signature_case(src, "_walk");
    assert!(
        d.pseudocode.contains("arg1[(byte_offset - 4) >> 2]")
            && d.pseudocode.contains("byte_offset -= 4"),
        "{}",
        d.pseudocode
    );
    let s = d.ssa.unwrap();
    assert!(!matches!(s.values[s.inputs[1]].ty, Type::Pointer { .. }));
    let mut mem = BTreeMap::new();
    let entry = s.blocks[0].address;
    let code = BTreeMap::from([(entry, s)]);
    for i in 1..=17 {
        interpreter::store(&mut mem, 0x1000 + (i - 1) * 4, 32, i);
        assert_eq!(
            interpreter::run(&code, entry, &[0x1000, i], &mut mem, 0),
            i * (i + 1) / 2
        );
    }
    for bad in [
        src.replace("#2", "#1"),
        src.replace("x8,x8,#4", "x8,x8,#8"),
        src.replace("x8,x8,#4", "w8,w8,#4"),
        src.replace("x0,#4", "x0,#3"),
    ] {
        let d = signature_case(&bad, "_walk");
        assert!(!d.pseudocode.contains("arg1["), "{}", d.pseudocode);
    }
}

#[test]
fn loop_cursor_recovers_record_fields_in_both_directions() {
    for (update, delta) in [("add", 1), ("sub", -1)] {
        let src = format!(
            ".text
.globl _scan
_scan:
 mov x8,#0
1:
 ldr x9,[x0]
 ldr x10,[x0,#16]
 add x8,x8,x9
 add x8,x8,x10
 {update} x0,x0,#24
 subs x1,x1,#1
 b.ne 1b
 mov x0,x8
 ret"
        );
        let d = signature_case(&src, "_scan");
        let s = d.ssa.unwrap();
        assert!(
            d.pseudocode.contains(&format!("&cursor[{delta}]"))
                && d.pseudocode.contains("cursor->field_10"),
            "{}",
            d.pseudocode
        );
        assert_eq!(s.records[&s.inputs[0]].stride, Some(24));
        let entry = s.blocks[0].address;
        let code = BTreeMap::from([(entry, s)]);
        let mut mem = BTreeMap::new();
        for i in 0..9 {
            interpreter::store(&mut mem, 0x1000 + i * 24, 64, i);
            interpreter::store(&mut mem, 0x1010 + i * 24, 64, 10 * i);
        }
        let start = if delta == 1 { 0x1000 } else { 0x1000 + 8 * 24 };
        assert_eq!(
            interpreter::run(&code, entry, &[start, 9], &mut mem, 0),
            396
        );
        let bad = signature_case(&src.replace("#24", "#16"), "_scan");
        assert!(!bad.pseudocode.contains("cursor->"), "{}", bad.pseudocode);
    }
}

#[test]
fn compiled_strides_preserve_returns_and_every_written_byte() {
    let tmp = tempfile::tempdir().unwrap();
    for opt in ["-O2", "-Os"] {
        let lib = tmp.path().join("strides.dylib");
        assert!(
            Command::new("cc")
                .args([
                    "-arch",
                    "arm64",
                    opt,
                    "-dynamiclib",
                    "tests/fixtures/strides.c",
                    "-o"
                ])
                .arg(&lib)
                .status()
                .unwrap()
                .success()
        );
        let bytes = fs::read(lib).unwrap();
        let image = Image::parse(&bytes).unwrap();
        let session = Session::new(&image).unwrap();
        for name in ["_lookup_pair", "_adjust", "_reverse_total"] {
            let entry = session.resolve(Some(name)).unwrap();
            let d = session.decompile(entry).unwrap();
            let s = d.ssa.unwrap();
            let text = d.pseudocode;
            assert!(
                matches!(s.values[s.inputs[0]].ty, Type::Pointer { .. }),
                "{text}"
            );
            if name == "_lookup_pair" || (name == "_adjust" && opt == "-Os") {
                assert!(
                    s.records
                        .get(&s.inputs[0])
                        .is_some_and(|r| r.stride == Some(16)),
                    "{text}"
                );
            }
            if name == "_adjust" && opt == "-Os" {
                assert!(
                    text.contains("cursor->field_0")
                        && text.contains("cursor->field_8 =")
                        && text.contains("&cursor[1]")
                        && !text.contains("arg1 + 8"),
                    "{text}"
                );
            }
            let code = BTreeMap::from([(entry, s)]);
            for trial in 0u64..128 {
                let mut mem = BTreeMap::new();
                let data = std::array::from_fn::<_, 32, _>(|i| {
                    (trial + 17)
                        .wrapping_mul(0xcbf29ce484222325)
                        .rotate_left(i as u32)
                });
                for (i, &x) in data.iter().enumerate() {
                    interpreter::store(&mut mem, 0x2000 + i as u64 * 8, 64, x);
                }
                let mut expected = mem.clone();
                let n = trial % 17;
                let arg = if name == "_lookup_pair" {
                    trial.wrapping_mul(0x9e3779b97f4a7c15)
                } else {
                    n
                };
                let result = match name {
                    "_lookup_pair" => {
                        let j = ((arg >> 7) & 15) as usize * 2;
                        data[j] ^ data[j + 1].wrapping_add(arg)
                    }
                    "_adjust" => {
                        let mut sum = 0u64;
                        for i in 0..n {
                            sum = sum.wrapping_add(data[2 * i as usize]);
                            interpreter::store(&mut expected, 0x2008 + i * 16, 64, sum);
                        }
                        sum
                    }
                    _ => data[..n as usize]
                        .iter()
                        .rev()
                        .fold(0u64, |sum, x| (sum ^ x).wrapping_add(19)),
                };
                assert_eq!(
                    interpreter::run(&code, entry, &[0x2000, arg], &mut mem, 0),
                    result,
                    "{opt} {text}"
                );
                assert_eq!(mem, expected, "{opt} {text}");
            }
        }
    }
}

#[test]
fn interior_cursor_must_not_escape_or_be_stored_as_a_value() {
    let src = ".text
.globl _shift
_shift:
 add x8,x0,#8
1:
 ldur x9,[x8,#-8]
 str x9,[x8]
 add x8,x8,#16
 subs x1,x1,#1
 b.ne 1b
 mov x0,x9
 ret";
    let ok = signature_case(src, "_shift");
    assert!(
        ok.pseudocode.contains("cursor->field_8"),
        "{}",
        ok.pseudocode
    );
    for bad in [
        src.replace("str x9", "str x8"),
        src.replace("mov x0,x9", "mov x0,x8"),
        src.replace("#-8", "#-16"),
    ] {
        let d = signature_case(&bad, "_shift");
        assert!(!d.pseudocode.contains("cursor->"), "{}", d.pseudocode);
    }
}

#[test]
fn separate_latch_keeps_cursor_update_on_the_taken_edge() {
    let src = ".text
.globl _sum
_sum:
 mov x8,#0
1:
 ldr x9,[x0]
 ldr x10,[x0,#8]
 cbz x9,2f
 add x8,x8,x10
2:
 add x0,x0,#16
 subs x1,x1,#1
 b.ne 1b
 mov x0,x8
 ret";
    let d = signature_case(src, "_sum");
    let s = d.ssa.unwrap();
    let text = d.pseudocode;
    assert!(
        text.contains("cursor->field_8") && text.contains("&cursor[1]"),
        "{text}"
    );
    assert!(
        !text
            .lines()
            .any(|l| l.contains(" = &cursor[1]") && !l.contains("cursor =")),
        "{text}"
    );
    let entry = s.blocks[0].address;
    let code = BTreeMap::from([(entry, s)]);
    let mut mem = BTreeMap::new();
    for i in 0..16 {
        interpreter::store(&mut mem, 0x2000 + 16 * i, 64, i % 2);
        interpreter::store(&mut mem, 0x2008 + 16 * i, 64, i);
    }
    assert_eq!(
        interpreter::run(&code, entry, &[0x2000, 16], &mut mem, 0),
        64
    );
}

#[test]
fn record_result_tracks_a_sparse_second_argument() {
    let source = r#".text
.globl _second
_second:
    mov x0,x1
    ret
.globl _caller
_caller:
    stp x29,x30,[sp,#-16]!
    ldr x8,[x0]
    ldr w9,[x0,#8]
    mov x1,x0
    mov x0,#0
    bl _second
    ldp x29,x30,[sp],#16
    ret
"#;
    let d = signature_case(source, "_caller");
    let s = d.ssa.as_ref().unwrap();
    let input = s.records.get(&s.inputs[0]).expect("record argument");
    let call = s
        .values
        .iter()
        .position(|v| matches!(v.op, uda_analysis::ssa::Op::Call { .. }))
        .unwrap();
    assert_eq!(s.records.get(&call), Some(input), "{}", d.pseudocode);
    assert_eq!(s.result_record.as_ref(), Some(input), "{}", d.pseudocode);
}
