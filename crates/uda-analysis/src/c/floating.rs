//! GNU C11 lowering. Every bit reinterpretation goes through a union,
//! never an integer-to-float conversion. Multi-use inputs are captured once.
use std::collections::BTreeSet;
pub(super) fn declarations(used: &BTreeSet<String>) -> String {
    used.iter().map(|s| format!("    {s}\n")).collect()
}
fn scalar(w: u8) -> (&'static str, &'static str) {
    if w == 32 {
        ("float", "unsigned int")
    } else {
        ("double", "unsigned long long")
    }
}
fn bitcast(types: &mut BTreeSet<String>, w: u8, v: &str, encode: bool) -> String {
    let (f, u) = scalar(w);
    types.insert(format!("typedef union {{ {f} f; {u} u; }} Uda{w};"));
    let (to, from) = if encode { ("u", "f") } else { ("f", "u") };
    format!("((Uda{w}){{ .{from} = {v} }}).{to}")
}
pub(super) fn lower(types: &mut BTreeSet<String>, name: &str, args: &[String]) -> Option<String> {
    let op = name.strip_prefix("fp_")?;
    let x = args.first()?;
    if let Some(f) = op.strip_prefix("scalar_") {
        let arity = match f {
            "fma" | "fmaf" => 3,
            "isunordered" | "islessgreater" => 2,
            "fabs" | "fabsf" | "sqrt" | "sqrtf" | "ceil" | "ceilf" | "floor" | "floorf"
            | "round" | "roundf" | "trunc" | "truncf" => 1,
            _ => return None,
        };
        return (args.len() == arity).then(|| format!("__builtin_{f}({})", args.join(", ")));
    }
    let y = || args.get(1);
    let z = || args.get(2);
    if let Some(w) = op.strip_prefix("merge") {
        let y = y()?;
        if w == "hi" {
            return Some(format!(
                "((unsigned long long)({x}) | ((unsigned __int128)({y}) << 64))"
            ));
        }
        let u = match w {
            "32" => "unsigned int",
            "64" => "unsigned long long",
            _ => return None,
        };
        return Some(format!(
            "((({x}) & (~(unsigned __int128)0 << {w})) | ({u})({y}))"
        ));
    }
    if let Some(t) = op.strip_prefix("insert") {
        let mut parts = t.split('_').map(|p| p.parse::<usize>().ok());
        let (w, k, j) = (parts.next()??, parts.next()??, parts.next()??);
        if !matches!(w, 8 | 16 | 32 | 64) || k >= 128 / w || j >= 128 / w {
            return None;
        }
        let mask = format!("(((unsigned __int128)1 << {w}) - 1)");
        return Some(format!(
            "((({x}) & ~({mask} << {})) | (((({}) >> {}) & {mask}) << {}))",
            k * w,
            y()?,
            j * w,
            k * w
        ));
    }
    if op
        .as_bytes()
        .windows(2)
        .any(|p| p[0].is_ascii_digit() && p[1] == b'x')
        || op.starts_with("shuffle")
        || op.starts_with("permute")
        || op.starts_with("unpack")
    {
        return packed(types, op, args);
    }
    let w = if op.ends_with("32") {
        32
    } else if op.ends_with("64") {
        64
    } else {
        return None;
    };
    let kind = &op[..op.len() - 2];
    if matches!(kind, "bits" | "value") {
        return Some(bitcast(types, w, x, kind == "bits"));
    }
    if kind == "neg" || kind == "abs" {
        let sign = if w == 32 {
            "0x80000000u"
        } else {
            "0x8000000000000000ull"
        };
        let how = if kind == "neg" { "^ " } else { "& ~" };
        return Some(format!("(({})({x}) {how}{sign})", scalar(w).1));
    }
    if op.starts_with("sat") || op.starts_with("trunc") {
        let (left, right) = op.split_once('_')?;
        let input = bitcast(types, if left.ends_with("32") { 32 } else { 64 }, x, false);
        let signed = right.starts_with('i');
        let ty = scalar(w).1;
        let cast = if signed { &ty[2..] } else { ty };
        let exp = if signed { w - 1 } else { w };
        let min = if signed {
            format!("0x1p{exp} * -1.0")
        } else {
            "0.0".to_owned()
        };
        let low = if signed {
            format!("(({ty})1 << {exp})")
        } else {
            "0".into()
        };
        let high = if signed {
            format!("({low} - 1)")
        } else {
            format!("~({ty})0")
        };
        // A C cast outside the destination range is undefined, even if
        // the result is subsequently discarded. Zero the source *bits*
        // first (NaN * 0 is still NaN), then combine the endpoint masks.
        let invalid = if op.starts_with("trunc") {
            format!("({low} & -({ty})(!valid))")
        } else {
            format!("({low} & -({ty})(v < {min})) | ({high} & -({ty})(v >= 0x1p{exp}))")
        };
        let bits = bitcast(types, 64, "v", true);
        let safe = bitcast(
            types,
            64,
            &format!("{bits} & -(unsigned long long)valid"),
            false,
        );
        return Some(format!(
            "({{ double v = {input}; int valid = (v >= {min}) & (v < 0x1p{exp}); ({ty})({cast})({safe}) | {invalid}; }})"
        ));
    }
    if let Some(src) = kind.strip_prefix("from") {
        let t = match src {
            "i32_" => "int",
            "u32_" => "unsigned int",
            "i64_" => "long long",
            "u64_" => "unsigned long long",
            _ => return None,
        };
        return Some(bitcast(types, w, &format!("({t})({x})"), true));
    }
    let a = bitcast(types, if kind == "convert" { 96 - w } else { w }, x, false);
    let mut b = || Some(bitcast(types, w, y()?, false));
    let suf = if w == 32 { "f" } else { "" };
    let value = match kind {
        "add" | "sub" | "mul" | "div" => format!("{a} {} {}", symbol(kind)?, b()?),
        "convert" => a,
        "sqrt" | "ceil" | "floor" | "round" => format!("__builtin_{kind}{suf}({a})"),
        "fix" => format!("__builtin_trunc{suf}({a})"),
        "fma" => {
            let b = b()?;
            let c = bitcast(types, w, z()?, false);
            format!("__builtin_fma{suf}({a}, {b}, {c})")
        }
        "cmp" => {
            return Some(format!(
                "({{ {} a = {a}, b = {}; (a < b) | ((a == b) << 1) | ((a > b) << 2) | (__builtin_isunordered(a, b) << 3); }})",
                scalar(w).0,
                b()?
            ));
        }
        "min" | "max" | "amax" | "amin" | "nmin" | "nmax" => {
            // SSE chooses the second operand on equality and unordered.
            // ARM distinguishes signed zeros and quiets signaling NaNs.
            let (f, u) = scalar(w);
            let sign = if kind.ends_with("max") { ">" } else { "<" };
            let mut body = format!(
                "{f} a = {a}, b = {}; {u} x = ((Uda{w}){{.f=a}}).u, y = ((Uda{w}){{.f=b}}).u; ",
                b()?
            );
            if kind.len() == 3 {
                body.push_str(&format!("y ^ ((x ^ y) & -({u})(a {sign} b));"));
            } else {
                let tie = if sign == ">" { "!" } else { "!!" };
                let quiet = if w == 32 {
                    "0x400000u"
                } else {
                    "0x8000000000000ull"
                };
                let numeric = if kind.starts_with('n') {
                    // A single quiet NaN loses to a number. A signaling
                    // NaN always wins, even against another quiet NaN.
                    format!(
                        "int sx = nx & !(x & {quiet}), sy = ny & !(y & {quiet}); int nan = sx | sy | (nx & ny); int left = sx | (nx & !sy);"
                    )
                } else {
                    "int nan = nx | ny; int left = nx;".into()
                };
                body.push_str(&format!(
                    "int nx = !!__builtin_isnan(a), ny = !!__builtin_isnan(b); {numeric}                      int take = ny | (a {sign} b) | ((a == b) & {tie}__builtin_signbit(a));                      {u} value = y ^ ((x ^ y) & -({u})take);                      {u} payload = (y ^ ((x ^ y) & -({u})left)) | {quiet};                      value ^ ((value ^ payload) & -({u})nan);"));
            }
            return Some(format!("({{ {body} }})"));
        }
        "eq" | "lt" | "le" | "un" | "ne" | "nlt" | "nle" | "ord" => {
            let test = predicate(kind, "a", "b")?;
            return Some(format!(
                "({{ {} a = {a}, b = {}; -({})({test}); }})",
                scalar(w).0,
                b()?,
                scalar(w).1
            ));
        }
        _ => return None,
    };
    Some(bitcast(types, w, &value, true))
}
fn predicate(kind: &str, a: &str, b: &str) -> Option<String> {
    Some(match kind {
        "un" => format!("__builtin_isunordered({a},{b})"),
        "ord" => format!("!__builtin_isunordered({a},{b})"),
        "nlt" => format!("!({a} < {b})"),
        "nle" => format!("!({a} <= {b})"),
        _ => format!(
            "{a} {} {b}",
            match kind {
                "eq" => "==",
                "ne" => "!=",
                "gt" => ">",
                "lt" => "<",
                "ge" => ">=",
                "le" => "<=",
                _ => return None,
            }
        ),
    })
}
fn symbol(k: &str) -> Option<char> {
    Some(match k {
        "add" => '+',
        "sub" => '-',
        "mul" => '*',
        "div" => '/',
        _ => return None,
    })
}
fn unsigned(bits: usize) -> Option<&'static str> {
    Some(match bits {
        8 => "unsigned char",
        16 => "unsigned short",
        32 => "unsigned int",
        64 => "unsigned long long",
        _ => return None,
    })
}
fn vector_type(
    types: &mut BTreeSet<String>,
    elem: &str,
    kind: &str,
    bits: usize,
    lanes: usize,
) -> String {
    let ty = format!("Uda{kind}{bits}x{lanes}");
    types.insert(format!(
        "typedef {elem} {ty} __attribute__((vector_size({})));",
        bits * lanes / 8
    ));
    ty
}
fn packed(types: &mut BTreeSet<String>, op: &str, args: &[String]) -> Option<String> {
    let (op, control) = if let Some((s, v)) = op.split_once('_') {
        (s, v.parse::<usize>().ok()?)
    } else {
        (op, 0)
    };
    let (kind, shape) = op.split_at(op.find(|c: char| c.is_ascii_digit())?);
    let (lanes, bits) = match shape {
        "32" | "4x32" => (4, 32),
        "64" | "2x64" => (2, 64),
        "2x32" => (2, 32),
        "4x16" => (4, 16),
        "8x8" => (8, 8),
        "8x16" => (8, 16),
        "16x8" => (16, 8),
        _ => return None,
    };
    let total = lanes * bits;
    let integer = kind.starts_with('i')
        || matches!(
            kind,
            "shuffle" | "unpack" | "permute" | "dup" | "rev" | "mask"
        );
    let elem = if integer {
        unsigned(bits)?
    } else if bits == 32 {
        "float"
    } else {
        "double"
    };
    let ty = vector_type(types, elem, if integer { "U" } else { "F" }, bits, lanes);
    let word = if total == 128 {
        "unsigned __int128"
    } else {
        "unsigned long long"
    };
    let mut body = String::new();
    if kind == "dup" {
        if control >= 128 / bits {
            return None;
        }
        body = format!(
            "{elem} a = (unsigned __int128)({}) >> {}; ",
            args.first()?,
            control * bits
        );
    } else {
        for (var, arg) in ["a", "b", "c"].iter().zip(args) {
            body.push_str(&format!("{ty} {var} = ({ty})({word})({arg}); "));
        }
    }
    let result = match kind {
        "ishl" | "ishr" | "isar" => {
            if control >= bits && kind != "isar" {
                "0".into()
            } else if kind == "isar" {
                let signed = vector_type(types, &elem[2..], "I", bits, lanes);
                format!("({ty})((({signed})a) >> {})", control.min(bits - 1))
            } else {
                format!("a {} {control}", if kind == "ishl" { "<<" } else { ">>" })
            }
        }
        "ineg" => "-a".into(),
        "ieq" | "igt" | "iugt" | "iuge" | "isubsat" | "imax" | "imin" | "ismax" | "ismin" => {
            let signed = matches!(kind, "igt" | "ismax" | "ismin");
            let t = if signed {
                vector_type(types, &elem[2..], "I", bits, lanes)
            } else {
                ty.clone()
            };
            let cmp = match kind {
                "ieq" => "==",
                "iuge" => ">=",
                "imin" | "ismin" => "<",
                _ => ">",
            };
            let mask = format!("({ty})((({t})a) {cmp} (({t})b))");
            if kind == "isubsat" {
                format!("(a - b) & {mask}")
            } else if kind.ends_with("max") || kind.ends_with("min") {
                format!("b ^ ((a ^ b) & {mask})")
            } else {
                mask
            }
        }
        "iswide" | "iuwide" => {
            let w = bits / 2;
            let signed = kind == "iswide";
            let t = unsigned(w)?;
            let narrow = vector_type(
                types,
                if signed { &t[2..] } else { t },
                if signed { "I" } else { "U" },
                w,
                lanes,
            );
            format!("__builtin_convertvector(({narrow})(unsigned long long)({word})a, {ty})")
        }
        "inarrow" => {
            let narrow = vector_type(types, unsigned(bits / 2)?, "U", bits / 2, lanes);
            format!("(unsigned long long)__builtin_convertvector(a >> {control}, {narrow})")
        }
        "imulwide" => format!("(unsigned long long)a[0] * b[0] | ((({word})a[2] * b[2]) << 64)"),
        "ipacku" | "ipacks" => {
            let half = bits / 2;
            let (lo, hi) = if kind == "ipacku" {
                (0, 255)
            } else {
                (-(1 << (half - 1)), (1 << (half - 1)) - 1)
            };
            let signed = vector_type(types, &elem[2..], "I", bits, lanes);
            let narrow = vector_type(types, unsigned(half)?, "U", half, lanes);
            for name in ["a", "b"] {
                body.push_str(&format!("{signed} s{name} = ({signed}){name}; s{name} ^= (s{name} ^ {lo}) & (s{name} < {lo}); s{name} ^= (s{name} ^ {hi}) & (s{name} > {hi}); "));
            }
            format!(
                "(unsigned long long)__builtin_convertvector(sa,{narrow}) | (({word})(unsigned long long)__builtin_convertvector(sb,{narrow}) << 64)"
            )
        }
        "isfloat" | "iufloat" => {
            let f = vector_type(
                types,
                if bits == 32 { "float" } else { "double" },
                "F",
                bits,
                lanes,
            );
            let from = if kind == "isfloat" {
                vector_type(types, &elem[2..], "I", bits, lanes)
            } else {
                ty.clone()
            };
            format!("__builtin_convertvector(({from})a, {f})")
        }
        "satint" | "satuint" | "truncint" => {
            let dest = vector_type(types, unsigned(bits)?, "U", bits, lanes);
            let target = if kind == "satuint" { "u" } else { "i" };
            let how = if kind == "truncint" { "trunc" } else { "sat" };
            let mut values = vec![];
            for k in 0..lanes {
                let bits = bits as u8;
                let input = bitcast(types, bits, &format!("a[{k}]"), true);
                values.push(lower(
                    types,
                    &format!("fp_{how}{bits}_{target}{bits}"),
                    &[input],
                )?);
            }
            format!("({dest}){{ {} }}", values.join(", "))
        }
        "extend" => {
            let double = vector_type(types, "double", "F", 64, 2);
            format!("({double}){{ a[0], a[1] }}")
        }
        "reduce" => {
            let single = vector_type(types, "float", "F", 32, 4);
            format!("({single}){{ a[0], a[1], 0, 0 }}")
        }
        "iziplo" | "iziphi" | "iuzplo" | "iuzphi" | "itrnlo" | "itrnhi" | "ipermlo" | "ipermhi" => {
            let offset = usize::from(kind.ends_with("hi"));
            let parts = (0..lanes)
                .map(|j| {
                    let k = if kind.starts_with("izip") {
                        lanes * (j % 2) + offset * lanes / 2 + j / 2
                    } else if kind.starts_with("iuzp") {
                        2 * j + offset
                    } else if kind.starts_with("itrn") {
                        lanes * (j % 2) + 2 * (j / 2) + offset
                    } else if j / 4 == offset {
                        offset * 4 + ((control >> (2 * (j % 4))) & 3)
                    } else {
                        j
                    };
                    k.to_string()
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "__builtin_shufflevector(a, {}, {parts})",
                if args.len() == 1 { "a" } else { "b" }
            )
        }
        "shuffle" | "unpack" | "permute" => {
            let mut parts = vec![];
            for j in 0..lanes {
                let (vec, k) = if kind == "unpack" {
                    (if j % 2 == 0 { "a" } else { "b" }, control * 2 + j / 2)
                } else {
                    (
                        if kind == "permute" || j < lanes / 2 {
                            "a"
                        } else {
                            "b"
                        },
                        (control >> (if bits == 32 { 2 * j } else { j })) & (lanes - 1),
                    )
                };
                parts.push(format!("{vec}[{k}]"));
            }
            format!("({ty}){{ {} }}", parts.join(", "))
        }
        "mask" => (0..lanes)
            .map(|k| format!("((a[{k}] >> {}) << {k})", bits - 1))
            .collect::<Vec<_>>()
            .join(" | "),
        "rev" => format!(
            "({ty}){{ {} }}",
            (0..lanes)
                .map(|k| format!("a[{}]", k ^ 1))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        "min" | "max" => {
            let sign = if kind == "min" { "<" } else { ">" };
            let mask = vector_type(types, unsigned(bits)?, "U", bits, lanes);
            format!("({mask})b ^ ((({mask})a ^ ({mask})b) & ({mask})(a {sign} b))")
        }
        "eq" | "lt" | "le" | "un" | "ne" | "nlt" | "nle" | "ord" | "gt" | "ge" => {
            let parts = (0..lanes)
                .map(|k| {
                    let test = predicate(kind, &format!("a[{k}]"), &format!("b[{k}]"))?;
                    Some(format!(
                        "((-({word})({test}) & ((({word})1 << {bits}) - 1)) << {})",
                        k * bits
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            parts.join(" | ")
        }
        "dup" => format!("({ty}){{ {} }}", vec!["a"; lanes].join(", ")),
        "neg" => "-a".into(),
        "amin" | "amax" | "nmin" | "nmax" => {
            let mut parts = vec![];
            for k in 0..lanes {
                let w = bits as u8;
                // Distinct outer names prevent shadowing inside scalar min/max.
                let lhs = bitcast(types, w, &format!("lhs[{k}]"), true);
                let rhs = bitcast(types, w, &format!("rhs[{k}]"), true);
                let v = lower(types, &format!("fp_{kind}{w}"), &[lhs, rhs])?;
                parts.push(bitcast(types, w, &v, false));
            }
            body.push_str(&format!("{ty} lhs = a, rhs = b; "));
            format!("({ty}){{ {} }}", parts.join(", "))
        }
        "floor" | "ceil" | "round" | "trunc" | "sqrt" | "abs" | "fma" | "fms" => {
            let suffix = if bits == 32 { "f" } else { "" };
            let mut parts = vec![];
            for k in 0..lanes {
                parts.push(match kind {
                    "abs" => format!("__builtin_fabs{suffix}(a[{k}])"),
                    "floor" | "ceil" | "round" | "trunc" | "sqrt" => {
                        format!("__builtin_{kind}{suffix}(a[{k}])")
                    }
                    _ => format!(
                        "__builtin_fma{suffix}({}a[{k}], b[{k}], c[{k}])",
                        if kind == "fms" { "-" } else { "" }
                    ),
                });
            }
            format!("({ty}){{ {} }}", parts.join(", "))
        }
        _ => format!("a {} b", symbol(kind.trim_start_matches('i'))?),
    };
    Some(format!("({{ {body}({word})({result}); }})"))
}

// Without an established signature, expose unresolved vector live-ins like
// other entry registers. Only a dominating, full assignment kills the input.
pub(super) fn needs_entry(body: &str, reg: &str) -> bool {
    for line in body.lines().map(str::trim) {
        if ["if (", "for (", "while (", "switch (", "do {", "goto "]
            .iter()
            .any(|v| line.starts_with(v))
            || line.ends_with(':')
        {
            return true;
        }
        let mentions = |s: &str| {
            s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|t| t == reg)
        };
        if let Some(rhs) = line.strip_prefix(reg).and_then(|s| s.strip_prefix(" = ")) {
            return mentions(rhs);
        }
        if mentions(line) {
            return true;
        }
    }
    false
}
