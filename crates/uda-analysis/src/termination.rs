//! Structural non-return inference for stripped images. A missing fallthrough
//! alone proves nothing. Follow all terminal dependencies to a closed set
//! with no normal returns and a known non-returning endpoint.
use super::*;

fn direct_call(i: &Inst) -> Option<u64> {
    if let Flow::Call(Some(t)) = i.flow
        && i.indirect.is_none()
    {
        Some(t)
    } else {
        None
    }
}

fn dependencies(g: &Graph, targets: &mut VecDeque<u64>) -> Option<bool> {
    // Keep only warnings which we can account for explicitly below. An
    // indirect call can fall through normally and does not prove termination.
    if g.warnings.iter().any(|w| {
        ![
            "control leaves estimated function range at ",
            "control stops at ",
            "unresolved indirect call at ",
        ]
        .iter()
        .any(|p| w.starts_with(p))
    }) {
        return None;
    }
    let mut known = false;
    let mut terminal = false;
    for b in &g.blocks {
        let (last, body) = b.instructions.split_last()?;
        if last.no_return {
            known = true;
            terminal = true;
            continue;
        }
        if !b.successors.is_empty() {
            for &t in &b.successors {
                if g.blocks.binary_search_by_key(&t, |b| b.address).is_err() {
                    // Only a direct call with no in-function continuation.
                    if last.next != t {
                        return None;
                    }
                    targets.push_back(direct_call(last)?);
                    terminal = true;
                }
            }
            continue;
        }
        terminal = true;
        match last.flow {
            Flow::Tail(dest) if last.indirect.is_none() => targets.push_back(dest),
            Flow::Stop if last.text.starts_with("brk ") => {
                // A breakpoint is not a non-return proof. Require a direct
                // non-returning call on every route that reaches the trap.
                if let Some(i) = body.last() {
                    targets.push_back(direct_call(i)?);
                } else {
                    if b.address == g.function.address {
                        return None;
                    }
                    let mut found = false;
                    for p in g
                        .blocks
                        .iter()
                        .filter(|p| p.successors.contains(&b.address))
                    {
                        let (edge, prefix) = p.instructions.split_last()?;
                        let call = if matches!(edge.flow, Flow::Jump(_)) {
                            prefix.last()?
                        } else {
                            edge
                        };
                        targets.push_back(direct_call(call)?);
                        found = true;
                    }
                    if !found {
                        return None;
                    }
                }
            }
            _ => return None,
        }
    }
    // Two cold error paths can share a terminal call. Before proof its
    // apparent fallthrough enters the second path, which jumps back to it.
    // Require a closed graph (the checks above rejected all real exits),
    // a single direct call at that join and the usual external anchor.
    if !terminal && g.function.source == "unwind" {
        for b in &g.blocks {
            let [call] = b.instructions.as_slice() else {
                continue;
            };
            if b.successors.as_slice() != [call.next] {
                continue;
            }
            let Some(dest) = direct_call(call) else {
                continue;
            };
            if g.blocks.iter().any(|p| {
                p.address > b.address
                    && p.instructions
                        .last()
                        .is_some_and(|i| matches!(i.flow,Flow::Jump(t) if t==b.address))
            }) {
                targets.push_back(dest);
                return Some(false);
            }
        }
    }
    terminal.then_some(known)
}

impl Session<'_, '_> {
    pub(super) fn terminal_chain(&self, root: u64, remaining: &mut usize) -> bool {
        if self
            .proven_nonreturn
            .read()
            .is_ok_and(|known| known.contains(&root))
        {
            return true;
        }
        let mut work = VecDeque::from([root]);
        let mut seen = BTreeSet::new();
        let mut anchor = false;
        while let Some(addr) = work.pop_front() {
            if self.no_return(addr) {
                anchor = true;
                continue;
            }
            if !seen.insert(addr) {
                continue;
            }
            if seen.len() > 32 || *remaining == 0 || !self.names.contains_key(&addr) {
                return false;
            }
            // The nested walk never initiates another termination analysis.
            let Ok(g) = self.decode_graph(addr, (*remaining).min(1024), &BTreeMap::new(), false)
            else {
                return false;
            };
            *remaining = remaining.saturating_sub(g.count());
            let Some(known) = dependencies(&g, &mut work) else {
                return false;
            };
            anchor |= known;
        }
        if anchor
            && let Ok(mut cache) = self.proven_nonreturn.write()
            && cache.len() + seen.len() <= 32768
        {
            cache.extend(seen);
        }
        anchor
    }
}
