//! Split a structured pair at its top-level comma. A low half can be an
//! expression containing casts and memory reads. Keep conditional returns
//! inside their guard and avoid unsequenced side effects between halves.
use super::*;

fn read_only(nodes: &[Node]) -> bool {
    nodes.iter().all(|n| match n {
        Node::Name(_) => true,
        Node::Text(s) => !s.contains(['=', ';', '"']) && !s.contains("++") && !s.contains("--"),
        Node::Group(a) | Node::Cast(_, a) | Node::Load(_, a) => read_only(a),
        _ => false,
    })
}

impl Writer {
    pub(super) fn pair_result(&mut self, line: &str, high_bits: u8) -> Option<String> {
        let text = line.trim_start();
        let pad = &line[..line.len() - text.len()];
        let (guard, mut expr) = text.split_once("return (")?;
        if !guard.is_empty() && !(guard.starts_with("if (") && guard.ends_with(") ")) {
            return None;
        }
        let low = parse(&mut expr, 1)?;
        expr = expr.strip_prefix(',')?.trim_start();
        let high = parse(&mut expr, 1)?;
        if expr != ");"
            || low.is_empty()
            || high.is_empty()
            || !read_only(&low)
            || !read_only(&high)
        {
            return None;
        }
        let mut prefix = guard;
        let condition = self.expr(&parse(&mut prefix, 0)?);
        let a = self.expr(&low);
        let b = self.expr(&high);
        let wide = Ty::Int(self.word * 2, false).c();
        let hi = Ty::Int(high_bits, false).c();
        let word = self.unsigned();
        Some(format!(
            "{pad}{condition}return (({wide})({hi})({b}) << {}) | ({word})({a});",
            self.word
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::writer;
    #[test]
    fn conditional_pair_preserves_guard_and_width() {
        let mut w = writer();
        let out = w
            .pair_result("    if (x0 != 0) return ((load32(x0) - 1), x1);", 32)
            .unwrap();
        assert!(
            out.contains("if (x0 != 0) return")
                && out.contains("(unsigned int)(x1)")
                && out.contains("<< 64"),
            "{out}"
        );
        assert!(w.pair_result("return (foo(x0, x1), x1);", 64).is_none());
        assert!(w.pair_result("return (x0, x1, x2);", 64).is_none());
    }
}
