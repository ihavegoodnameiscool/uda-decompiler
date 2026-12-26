//! Double-width intermediates. The divide remains an ordered operation
//! even if neither half of the result is subsequently used.
use std::collections::BTreeMap;
pub(super) fn lower(
    helpers: &mut BTreeMap<String, (String, String)>,
    owner: &str,
    name: &str,
    args: &[String],
) -> Option<String> {
    let bits = match name {
        "umulhi32" | "smulhi32" | "x86_udiv32" | "x86_idiv32" => 32,
        "umulhi64" | "smulhi64" | "x86_udiv64" | "x86_idiv64" => 64,
        _ => return None,
    };
    let word = if bits == 32 { "int" } else { "long long" };
    let wide = if bits == 32 { "long long" } else { "__int128" };
    if name.contains("mulhi") {
        let [a, b] = args else { return None };
        let sign = if name.starts_with('s') {
            "signed"
        } else {
            "unsigned"
        };
        return Some(format!(
            "((unsigned {word})((unsigned {wide})((({sign} {wide})({sign} {word})({a})) * (({sign} {wide})({sign} {word})({b}))) >> {bits}))"
        ));
    }
    let [hi, lo, div] = args else { return None };
    // Keep the machine operation at its use site. Emit the checked
    // implementation only once per width/signedness, even inside loops.
    let symbol = format!("uda_{name}_{owner}");
    helpers.entry(symbol.clone()).or_insert_with(||{
        let signature=format!("unsigned {word} {symbol}(unsigned {word} hi, unsigned {word} lo, unsigned {word} divisor)");
        let mut body=format!("{signature} {{\n    unsigned {wide} numerator = ((unsigned {wide})hi << {bits}) | lo;\n    if (!divisor) __builtin_trap();\n");
        if name.starts_with("x86_i"){
            // Unsigned magnitudes also cover the most negative dividend.
            body.push_str(&format!("    unsigned neg = numerator >> {};
    unsigned flip = divisor >> {};
    if (neg) numerator = -numerator;
    if (flip) divisor = -divisor;
    unsigned {wide} q = numerator / divisor;
    if (q > (((unsigned {wide})1 << {}) - 1 + (neg ^ flip))) __builtin_trap();
    return (unsigned {word})((neg ^ flip) ? -q : q);
}}\n",2*bits-1,bits-1,bits-1));
        }else{
            body.push_str(&format!("    unsigned {wide} q = numerator / divisor;
    if (q >> {bits}) __builtin_trap();
    return (unsigned {word})q;
}}\n"));
        }
        (format!("    extern {signature};\n"),body)
    });
    Some(format!("{symbol}({hi}, {lo}, {div})"))
}
