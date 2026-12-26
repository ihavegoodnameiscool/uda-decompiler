//! Lower printer-only calling convention annotations without inventing a
//! prototype. Keep uncertain arguments visible, and jumps non-returning.
use super::*;

pub(super) fn arguments(s: &mut &str, depth: usize) -> Option<Vec<Vec<Node>>> {
    let mut args = vec![];
    if !s.starts_with(')') {
        loop {
            let mut arg = Vec::new();
            if let Some(rest) = s.strip_prefix("out = ") {
                arg.push(Node::Text("/* out */ ".into()));
                *s = rest;
            } else if let Some((reg, rest)) = s.split_once("? = ").filter(|(r, _)| register(r)) {
                arg.push(Node::Text(format!("/* {reg}? */ ")));
                *s = rest;
            }
            let value = parse(s, depth + 1)?;
            if value.is_empty() {
                return None;
            }
            arg.extend(value);
            args.push(arg);
            if !s.starts_with(',') {
                break;
            }
            *s = s[1..].trim_start();
        }
    }
    *s = s.strip_prefix(')')?;
    Some(args)
}

pub(super) fn callback(s: &str) -> Option<(&str, &str)> {
    let (name, tail) = s.strip_prefix("(*")?.split_once(")(")?;
    if !id(name) {
        return None;
    }
    let (params, rest) = tail.split_once(')')?;
    if params != "..."
        && !params.is_empty()
        && !params.split(", ").all(|p| Ty::parse(p, 64).is_some())
    {
        return None;
    }
    (rest == ";" || rest.starts_with(" = ")).then_some((name, rest))
}

pub(super) fn jump(s: &str) -> Option<String> {
    let (head, state) = s.strip_prefix("indirect_jump(")?.split_once(") with (")?;
    let (values, tail) = state.rsplit_once(");")?;
    let mut dest = String::new();
    for item in [head, values] {
        let mut rest = item.trim();
        while !rest.is_empty() {
            let (r, rhs) = rest.split_once(" = ")?;
            if !register(r) {
                return None;
            }
            rest = rhs;
            let nodes = parse(&mut rest, 1)?;
            if nodes.is_empty() {
                return None;
            }
            let n = rhs.len() - rest.len();
            if !dest.is_empty() {
                dest.push_str(", ")
            }
            write!(dest, "/* {r} */ {}", &rhs[..n]).ok()?;
            if !rest.is_empty() {
                rest = rest.strip_prefix(',')?.trim_start();
            }
        }
    }
    Some(format!("uda_indirect_jump({dest});{tail}"))
}

pub(super) fn pair(s: &str) -> Option<(&str, &str)> {
    let (lo, hi) = s.strip_prefix("return (")?.split_once(", ")?;
    let hi = hi.strip_suffix(");")?;
    let atom = |s: &str| id(s) || s.parse::<u64>().is_ok();
    (atom(lo) && atom(hi)).then_some((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jump_state_keeps_nested_commas_and_destination() {
        assert_eq!(
            jump("indirect_jump(x8 = (x1 + 4)) with (x0 = fun(x1, x2), sp = frame); /* pc */")
                .unwrap(),
            "uda_indirect_jump(/* x8 */ (x1 + 4), /* x0 */ fun(x1, x2), /* sp */ frame); /* pc */"
        );
        assert!(jump("indirect_jump(x8 = 2) with (bad = 7);").is_none());
    }
    #[test]
    fn callbacks_preserve_argument_annotations_and_unknowns() {
        let mut w = super::super::tests::writer();
        let c = w
            .line("    unknown result = (*callback)(x0? = load64(arg1), x1? = fun(a, b), ...);")
            .unwrap();
        assert!(
            c.contains("(*)())(callback)")
                && c.contains("/* x0? */")
                && c.contains("/* x1? */ fun(a, b)")
                && c.contains("uda_unknown_args()"),
            "{c}"
        );
        assert_eq!(
            w.line("    unknown (*callback)(...);").unwrap(),
            "    unsigned long long callback;"
        );
        assert!(w.line("    (*f)(x0? = );").is_none());
        assert!(w.line("    return (rax, rdx);").unwrap().contains("<< 64"));
    }
}
