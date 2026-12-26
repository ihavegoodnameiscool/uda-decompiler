//! Lower recovered array members to byte addresses for C export. In the
//! listing, &cursor[i] uses the record stride but cursor + n adds bytes.
use super::{Record, id, quoted};
use std::collections::BTreeMap;

fn index(s: &str) -> Option<(&str, &str)> {
    let (i, rest) = s.strip_prefix('[')?.split_once(']')?;
    if i.is_empty() || i.contains(['[', ';', '"', '\'', '{', '}']) || i.contains("/*") {
        return None;
    }
    Some((i, rest))
}
fn member<'a>(rec: &Record, base: &str, field: &'a str) -> Option<(String, &'a str)> {
    let field = field.strip_prefix("field_")?;
    let len = field.bytes().take_while(u8::is_ascii_hexdigit).count();
    let off = u64::from_str_radix(&field[..len], 16).ok()?;
    let mut matching = rec.fields.iter().filter(|f| f.offset == off);
    let bits = matching.next()?.bits;
    if matching.any(|f| f.bits != bits)
        || !matches!(bits, 8 | 16 | 32 | 64 | 128)
        || off.checked_add(u64::from(bits) / 8)? > rec.stride?
    {
        return None;
    }
    Some((format!("load{bits}(({base} + {off}))"), &field[len..]))
}

pub(super) fn lower<'a>(text: &str, records: impl Iterator<Item = &'a Record>) -> Option<String> {
    let mut types = BTreeMap::new();
    for rec in records.filter(|r| r.stride.is_some_and(|s| s > 0) && id(&r.name)) {
        if let Some(prev) = types.insert(rec.name.as_str(), rec)
            && (rec.fields != prev.fields || rec.stride != prev.stride)
        {
            return None;
        }
    }
    let mut names = BTreeMap::new();
    let mut output = String::with_capacity(text.len());
    for line in text.lines() {
        let mut s = line;
        let mut dest = None;
        while !s.is_empty() {
            if s.starts_with("//") {
                output.push_str(s);
                break;
            }
            if s.starts_with("/*") || s.starts_with(['"', '\'']) {
                let n = if s.starts_with("/*") {
                    s.find("*/")? + 2
                } else {
                    quoted(s)?
                };
                output.push_str(&s[..n]);
                s = &s[n..];
                continue;
            }
            if let Some(tail) = s.strip_prefix('&')
                && let Some((base, sub)) = tail.split_once('[')
                && (id(base)
                    || (base.starts_with("load64(")
                        && base.ends_with(')')
                        && !base.contains([';', '"', '&', ',', '[', ']'])
                        && base.matches('(').count() == base.matches(')').count()))
                && let Some(rec) = names.get(base).copied().or(dest)
            {
                let rec: &Record = rec;
                let (i, remaining) = index(&tail[base.len()..])?;
                if remaining.starts_with('.') || sub.is_empty() {
                    return None;
                }
                output.push_str(&format!("({base} + (u64({i}) * {}))", rec.stride?));
                s = remaining;
                continue;
            }
            let n = s
                .bytes()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                .count();
            if n == 0 {
                let ch = s.chars().next()?;
                output.push(ch);
                s = &s[ch.len_utf8()..];
                continue;
            }
            let token = &s[..n];
            s = &s[n..];
            if let Some(rec) = types.get(token).copied()
                && let Some(tail) = s.strip_prefix(" *")
            {
                let name = tail
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()?;
                if !id(name)
                    || names
                        .insert(name, rec)
                        .is_some_and(|old| old.name != rec.name)
                {
                    return None;
                }
                output.push_str("bits64 ");
                s = tail;
                continue;
            }
            if let Some(rec) = names.get(token).copied() {
                if s.starts_with(" = ") {
                    dest = Some(rec)
                }
                if let Some(field) = s.strip_prefix("->") {
                    let (value, tail) = member(rec, token, field)?;
                    output.push_str(&value);
                    s = tail;
                    continue;
                }
                if s.starts_with('[') {
                    let (i, tail) = index(s)?;
                    let addr = format!("({token} + (u64({i}) * {}))", rec.stride?);
                    let (value, tail) = member(rec, &addr, tail.strip_prefix('.')?)?;
                    output.push_str(&value);
                    s = tail;
                    continue;
                }
            }
            output.push_str(token);
        }
        output.push('\n')
    }
    Some(output)
}

#[test]
fn stride_and_member_width_are_independent() {
    let mut rec = Record {
        name: "record_test_s30".into(),
        stride: Some(48),
        fields: vec![crate::Field {
            offset: 28,
            bits: 32,
            read: true,
            written: true,
        }],
        receiver: false,
        table: None,
        bases: vec![],
    };
    let text = "bits32 f(record_test_s30 *p) {\n    record_test_s30 *e = &p[2];\n    e->field_1c = 5;\n    log(\"p[1].field_1c\");\n    return p[3].field_1c;\n}\n";
    let out = lower(text, [&rec].into_iter()).unwrap();
    assert!(out.contains("bits64 e = (p + (u64(2) * 48));"));
    assert!(out.contains("load32((e + 28)) = 5;"));
    assert!(out.contains("log(\"p[1].field_1c\");"));
    assert!(out.contains("load32(((p + (u64(3) * 48)) + 28))"));
    rec.stride = Some(30);
    assert!(lower(text, [&rec].into_iter()).is_none());
}
