use super::*;

pub(super) struct Job {
    pub bindings: Arc<uda_analysis::reconstruction::Bindings>,
    pub address: u64,
    pub entry: Option<u64>,
    pub generation: u64,
}
#[derive(Default)]
pub(super) struct Cache {
    items: VecDeque<(usize, Arc<Code>)>,
    bytes: usize,
}
impl Cache {
    pub fn get(&mut self, entry: u64) -> Option<Arc<Code>> {
        let i = self.items.iter().position(|(_, c)| c.entry == entry)?;
        let item = self.items.remove(i)?;
        let code = item.1.clone();
        self.items.push_front(item);
        Some(code)
    }
    pub fn peek(&self, entry: u64) -> Option<&Code> {
        self.items
            .iter()
            .find(|(_, c)| c.entry == entry)
            .map(|(_, c)| c.as_ref())
    }
    pub fn insert(&mut self, code: Arc<Code>) {
        let size = code.original.as_ref().map_or(0, String::len)
            + code
                .inputs
                .iter()
                .map(|i| i.accesses.len() * 160)
                .sum::<usize>()
            + code
                .spans
                .iter()
                .map(|s| s.capacity() * std::mem::size_of::<crate::pseudocode::Span>() + 24)
                .sum::<usize>()
            + code.lines.iter().map(|l| l.len() + 64).sum::<usize>()
            + code.calls.len() * 192
            + code
                .literals
                .values()
                .flatten()
                .map(|(s, _)| s.len() + 48)
                .sum::<usize>();
        if let Some(i) = self.items.iter().position(|(_, c)| c.entry == code.entry) {
            self.bytes -= self.items.remove(i).unwrap().0;
        }
        self.bytes += size;
        self.items.push_front((size, code));
        while self.items.len() > 96 || self.bytes > 16 * 1024 * 1024 {
            self.bytes -= self.items.pop_back().unwrap().0;
        }
    }
}

pub(super) type Reply = (u64, u64, Result<Arc<Code>, String>);
pub(super) fn run(
    session: &Session,
    requests: mpsc::Receiver<Job>,
    publish: mpsc::SyncSender<Reply>,
    generation: Arc<AtomicU64>,
    ctx: Context,
) {
    let mut next: Option<Job> = None;
    loop {
        let (mut job, mut idle) = if let Some(prediction) = next.take() {
            match requests.recv_timeout(Duration::from_millis(250)) {
                Ok(j) => (j, false),
                Err(mpsc::RecvTimeoutError::Timeout) => (prediction, true),
                Err(_) => break,
            }
        } else if let Ok(j) = requests.recv() {
            (j, false)
        } else {
            break;
        };
        for j in requests.try_iter() {
            job = j;
            idle = false;
        }
        let stale = || generation.load(Ordering::Relaxed) != job.generation;
        if stale() {
            continue;
        }
        let a = job.address;
        let entry = job
            .entry
            .or_else(|| {
                let candidate = session.previous_entry(a)?;
                if candidate == a {
                    return Some(a);
                }
                session
                    .graph(candidate)
                    .ok()?
                    .blocks
                    .iter()
                    .any(|b| b.address <= a && b.instructions.last().is_some_and(|i| i.next > a))
                    .then_some(candidate)
            })
            .unwrap_or(a);
        let result = session
            .decompile_cancellable(entry, &stale)
            .map(|mut report| {
                let original = if job.bindings.is_empty() {
                    None
                } else {
                    session
                        .reviewed_listing(&report, &job.bindings, &report.input_evidence())
                        .map(|text| std::mem::replace(&mut report.pseudocode, text))
                };
                let mut code = Code::from_report(report);
                code.original = original;
                code
            })
            .map(Arc::new)
            .map_err(|e| e.to_string());
        if stale() {
            continue;
        }
        if !idle
            && let Ok(code) = &result
            && let Some(t) = code.calls.values().filter_map(|c| c.target).find(|&t| {
                t != entry && !session.is_import(t) && session.previous_entry(t) == Some(t)
            })
        {
            next = Some(Job {
                bindings: job.bindings.clone(),
                address: t,
                entry: Some(t),
                generation: job.generation,
            });
        }
        if idle && result.is_err() {
            continue;
        }
        if publish.send((a, job.generation, result)).is_err() {
            break;
        }
        ctx.request_repaint();
    }
}
