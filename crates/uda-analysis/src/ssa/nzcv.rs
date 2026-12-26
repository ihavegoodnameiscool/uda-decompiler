//! ARM64 flag consumers. Build only predicates actually read by this graph.
//! Capture the guard before defining any flag produced by CCMP or CCMN.
use super::*;
use Term::*;

use crate::arm::nzcv_condition as fallback;
fn bin(op: &'static str, x: Term, y: Term) -> Term {
    Binary(op, Box::new(x), Box::new(y))
}
fn predicate(op: &'static str, w: u8, a: Term, b: Term, add: bool, logical: bool) -> Option<Term> {
    let cmp = |name, x, y| Compare(name, w, Box::new(x), Box::new(y));
    let sum = || bin(if add { "+" } else { "-" }, a.clone(), b.clone());
    let test = |x| cmp(x, sum(), Const(0));
    if logical {
        // ANDS and BICS clear C and V. Here a already holds the result.
        return Some(match op {
            "u>=" | "u>" | "vs" => Const(0),
            "u<" | "u<=" | "vc" => Const(1),
            "mi" => cmp("<", a, Const(0)),
            "pl" => cmp(">=", a, Const(0)),
            "==" | "!=" | "<" | ">" | "<=" | ">=" => cmp(op, a, Const(0)),
            _ => return None,
        });
    }
    Some(match op {
        "mi" => test("<"),
        "pl" => test(">="),
        "vc" | "vs" => {
            let mut diff = bin("^", a.clone(), b.clone());
            if add {
                diff = Unary("~".into(), Box::new(diff));
            }
            let overflow = bin("&", diff, bin("^", a.clone(), sum()));
            cmp(if op == "vs" { "<" } else { ">=" }, overflow, Const(0))
        }
        "==" | "!=" if add => test(op),
        "==" | "!=" | "<" | ">" | "<=" | ">=" | "u>" | "u<" | "u>=" | "u<=" if !add => {
            cmp(op, a, b)
        }
        // For addition, unsigned carry iff a > ~b, signed GE iff
        // a > ~b in signed order. HI and GT additionally require !Z.
        _ if add => {
            let how = match op {
                "u>=" | "u>" => "u>",
                "u<" | "u<=" => "u<=",
                ">=" | ">" => ">",
                "<" | "<=" => "<=",
                _ => return None,
            };
            let cond = cmp(how, a.clone(), Unary("~".into(), Box::new(b.clone())));
            match op {
                "u>" | ">" => bin("&", cond, test("!=")),
                "u<=" | "<=" => bin("|", cond, test("==")),
                _ => cond,
            }
        }
        _ => return None,
    })
}
impl Builder<'_> {
    pub(super) fn arm_flags(&mut self, detail: &ir::ArmFlags, zero: &Expr, w: u8) {
        let guard = detail
            .guard
            .map(|(cc, nzcv)| (self.term(&Expr::Condition(cc)), nzcv));
        let (a, b) = match &detail.inputs {
            Some((a, b)) => (self.term(a), self.term(b)),
            None => (self.term(zero), Const(0)),
        };
        let zero = self.term(zero);
        for op in self.conditions.clone() {
            let result = if matches!(op, "==" | "!=") {
                Some(Compare(op, w, Box::new(zero.clone()), Box::new(Const(0))))
            } else {
                predicate(
                    op,
                    w,
                    a.clone(),
                    b.clone(),
                    detail.add,
                    detail.inputs.is_none(),
                )
                .and_then(|t| {
                    if let Some((cond, mask)) = &guard {
                        Some(Select(
                            Box::new(cond.clone()),
                            Box::new(t),
                            Box::new(Const(fallback(*mask, op)?.into())),
                        ))
                    } else {
                        Some(t)
                    }
                })
            };
            self.define(
                &format!("flag_{op}"),
                1,
                result.map_or(Op::Unknown, Op::Assign),
            );
        }
    }
    pub(super) fn arm_compare(&mut self, a: Term, b: Term, w: u8) {
        for op in self.conditions.clone() {
            let value = predicate(op, w, a.clone(), b.clone(), false, false);
            self.define(
                &format!("flag_{op}"),
                1,
                value.map_or(Op::Unknown, Op::Assign),
            );
        }
    }

    pub(super) fn write_nzcv(&mut self, src: &Expr) {
        let packed = self.term(src);
        for op in self.conditions.clone() {
            let bit = |n| bin("&", bin(">>", packed.clone(), Const(n)), Const(1));
            let (n, z, c, v) = (bit(31), bit(30), bit(29), bit(28));
            let not = |x| bin("^", x, Const(1));
            let result = match op {
                "==" => z,
                "!=" => not(z),
                "mi" => n,
                "pl" => not(n),
                "vs" => v,
                "vc" => not(v),
                "u>=" => c,
                "u<" => not(c),
                "u>" => bin("&", c, not(z)),
                "u<=" => bin("|", not(c), z),
                ">=" => not(bin("^", n, v)),
                "<" => bin("^", n, v),
                ">" => not(bin("|", z, bin("^", n, v))),
                "<=" => bin("|", z, bin("^", n, v)),
                _ => {
                    self.define(&format!("flag_{op}"), 1, Op::Unknown);
                    continue;
                }
            };
            self.define(&format!("flag_{op}"), 1, Op::Assign(result));
        }
    }
}
