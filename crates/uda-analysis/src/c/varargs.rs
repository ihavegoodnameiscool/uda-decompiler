//! SysV AMD64 conditional vector spill in the prologue of variadic functions.
//! AL is supplied by the caller. The save area must remain addressable by va_arg.
use super::*;

pub(super) fn summarize(body: &mut String, w: &mut Writer) -> bool {
    let lines: Vec<_> = body.lines().collect();
    let Some(start) = lines
        .iter()
        .take(24)
        .position(|s| *s == "    if (((unsigned char)(rax)) != 0) {")
    else {
        return false;
    };
    if lines.get(start + 9) != Some(&"    }")
        || lines[..start].iter().any(|s| {
            s.contains("rax")
                || s.contains("xmm")
                || s.contains("/*")
                || s.ends_with(':')
                || s.contains('{')
                || s.contains('}')
        })
    {
        return false;
    }
    let Some(frame) = lines[..start].iter().rev().find_map(|l| {
        l.strip_prefix("    rsp -= ")?
            .strip_suffix(';')?
            .parse::<i64>()
            .ok()
    }) else {
        return false;
    };
    let fp = lines[..start].contains(&"    rbp = rsp;");
    let reg = if fp { "rbp" } else { "rsp" };
    let Some(base) = lines[start + 1]
        .strip_prefix(&format!(
            "        (*(unsigned __int128 *)(unsigned long long)(({reg} + "
        ))
        .and_then(|s| s.split_once(')'))
        .and_then(|(n, _)| n.parse::<i64>().ok())
    else {
        return false;
    };
    if !(128..=i32::MAX as i64).contains(&frame)
        || base % 16 != 0
        || !(if fp { -frame..=-128 } else { 0..=frame - 128 }).contains(&base)
    {
        return false;
    }
    for n in 0..8 {
        if lines[start + n + 1]
            != format!(
                "        (*(unsigned __int128 *)(unsigned long long)(({reg} + {}))) = xmm{n};",
                base + 16 * n as i64
            )
        {
            return false;
        }
    }
    let address = if fp {
        format!("rbp - {}", -base)
    } else {
        format!("rsp + {base}")
    };
    // Present an explicit ABI effect with all machine inputs. Never elide
    // stores or assume zero vector arguments from an absent prototype.
    let mut out = lines[..start].join("\n");
    writeln!(out,"\n    uda_sysv_save_xmm_if_al({address}, (unsigned char)rax, xmm0, xmm1, xmm2, xmm3, xmm4, xmm5, xmm6, xmm7);").unwrap();
    out.push_str(&lines[start + 10..].join("\n"));
    out.push('\n');
    w.calls.insert("uda_sysv_save_xmm_if_al".into());
    *body = out;
    true
}
