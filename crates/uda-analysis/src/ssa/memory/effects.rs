//! Express a bounded set of writes in terms of formal argument positions.
//! Instantiate it again at each call. A different base is a possible alias.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Write {
    pub cell: Cell,
    // Only an unconditional, full-width copy of a formal argument.
    pub source: Option<Id>,
}

pub(crate) struct Writes {
    mask: u16,
    regions: Vec<Write>,
}

impl Ssa {
    pub(super) fn actual_writes(
        &self,
        op: &Op,
        protos: &Prototypes,
        signatures: &BTreeMap<u64, u16>,
    ) -> Option<Vec<Write>> {
        let Op::Call {
            target: Some(t),
            arguments,
            output: None,
            partial: false,
            indirect: None,
            inferred: false,
            tlv: false,
            ..
        } = op
        else {
            return None;
        };
        let p = protos.get(t)?;
        if p.read_only {
            return Some(vec![]);
        }
        let w = p.writes.as_ref()?;
        if signatures.get(t) != Some(&w.mask) || arguments.len() != w.mask.count_ones() as usize {
            return None;
        }
        w.regions
            .iter()
            .map(|r| {
                let id = *arguments.get(r.cell.base)?;
                if self.values[id].bits != 64 {
                    return None;
                }
                let mut cell = Cell::new(self, &Term::Value(id, 64), r.cell.bits)?;
                cell.offset = cell.offset.checked_add(r.cell.offset)?;
                let source = r
                    .source
                    .and_then(|pos| arguments.get(pos).copied())
                    .filter(|&id| self.values[id].bits == 64);
                Some(Write { cell, source })
            })
            .collect()
    }

    pub(crate) fn writes(
        &self,
        abi: Abi,
        mask: u16,
        protos: &Prototypes,
        signatures: &BTreeMap<u64, u16>,
    ) -> Option<Writes> {
        if abi != Abi::Arm64 || mask > 0xff || !self.private_stack_safe(protos) {
            return None;
        }
        let formal = |id: Id| {
            let v = &self.values[id];
            if !matches!(v.op, Op::Input) || v.bits != 64 {
                return None;
            }
            let n = abi.args().iter().position(|&r| r == v.location)?;
            let bit = 1u16 << n;
            (mask & bit != 0).then_some((mask & (bit - 1)).count_ones() as usize)
        };
        let mut regions = vec![];
        for v in &self.values {
            match &v.op {
                Op::Store { address, value } => {
                    let cell = Cell::new(self, address, v.bits)?;
                    let source = match value {
                        Term::Value(id, 64) if v.bits == 64 => Some(*id),
                        _ => None,
                    };
                    regions.push(Write { cell, source });
                }
                Op::Call { .. } => regions.extend(self.actual_writes(&v.op, protos, signatures)?),
                _ => continue,
            }
            if regions.len() > 16 {
                return None;
            }
        }
        if regions.is_empty() {
            return None;
        }
        let definite = regions.len() == 1
            && self.blocks.len() == 1
            && matches!(self.blocks[0].exit, Exit::Return(_) | Exit::Void);
        for w in &mut regions {
            w.cell.base = formal(w.cell.base)?;
            w.source = w.source.filter(|_| definite).and_then(formal);
        }
        Some(Writes { mask, regions })
    }
}
