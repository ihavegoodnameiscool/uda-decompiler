//! Local program map. Persist structural evidence, never source text or AI replies.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    io::{BufReader, BufWriter, Write},
    time::{Duration, Instant},
};

pub const TOPICS: [(&str, &str); 10] = [
    (
        "Configuration",
        "config preference settings getenv options .ini .toml",
    ),
    (
        "Parsing",
        "pars deserialize decode json xml yaml tokenizer scanf",
    ),
    (
        "Storage",
        "storage storing saving loading fopen fclose fread fwrite file sqlite database directory path fs::",
    ),
    (
        "Network",
        "socket connect send recv http tcp udp network dns",
    ),
    (
        "Memory",
        "malloc calloc realloc alloc:: free memcpy memmove memset",
    ),
    (
        "Logging",
        "printf logger log:: println stderr stdout tracing",
    ),
    (
        "Errors",
        "error panic exception abort assert raise fail unwind",
    ),
    (
        "Concurrency",
        "thread spawn mutex atomic dispatch_ lock_ pthread",
    ),
    (
        "Interface",
        "window widget button render screen layout view::",
    ),
    (
        "Text",
        "string strlen strcmp utf8 utf16 ascii format_message",
    ),
];
fn classify(text: &str) -> u16 {
    let text = text[..text.floor_char_boundary(text.len().min(512))].to_ascii_lowercase();
    if text.starts_with("sub_") && text[4..].bytes().all(|c| c.is_ascii_hexdigit()) {
        return 0;
    }
    TOPICS.iter().enumerate().fold(0, |mask, (i, (_, words))| {
        if words.split_whitespace().any(|s| text.contains(s)) {
            mask | 1 << i
        } else {
            mask
        }
    })
}
fn topics(mask: u16) -> Vec<&'static str> {
    TOPICS
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, t)| t.0)
        .collect()
}
#[derive(Default, Serialize, Deserialize)]
pub struct Row {
    pub entry: u64,
    primary: Option<u32>,
    tags: u16,
    pub partial: bool,
    blocks: usize,
    // PC, target, data reference, inferred
    links: Vec<(u64, u64, bool, bool)>,
    extra: usize,
}
impl Row {
    fn group(&self) -> u32 {
        self.primary.unwrap_or_else(|| self.tags.trailing_zeros())
    }
    pub fn graph(g: &uda_analysis::Graph) -> Self {
        let name = g
            .function
            .name
            .rsplit("::")
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let primary = TOPICS
            .iter()
            .enumerate()
            .filter_map(|(i, (_, terms))| {
                terms
                    .split_whitespace()
                    .filter_map(|t| name.find(t))
                    .min()
                    .map(|pos| (pos, i as u32))
            })
            .min()
            .map(|(_, id)| id);
        Self {
            entry: g.function.address,
            primary,
            tags: classify(&g.function.name),
            partial: !g.warnings.is_empty() || g.calls.iter().any(|c| c.target.is_none()),
            blocks: g.blocks.len(),
            ..Default::default()
        }
    }
    pub fn failed(entry: u64) -> Self {
        Self {
            entry,
            partial: true,
            ..Default::default()
        }
    }
    pub fn add(
        &mut self,
        link: &analysis::Link,
        session: &uda_analysis::Session,
        data: &model::Binary,
    ) {
        let is_data = link.kind == "Data?";
        if !is_data && !link.kind.starts_with("Call") && !link.kind.starts_with("Tail") {
            return;
        }
        if self.links.len() >= 64 {
            self.extra += 1;
            return;
        }
        self.links
            .push((link.from, link.target, is_data, link.kind.ends_with('?')));
        if is_data {
            if let Some(offset) = data
                .borrow_dependent()
                .info()
                .sections
                .iter()
                .find_map(|s| s.file_offset?.checked_add(model::span(s, link.target)?))
                && let Some(bytes) = data.borrow_owner().get(offset as usize..)
            {
                let bytes = &bytes[..bytes.len().min(192)];
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                if end >= 4
                    && let Ok(text) = std::str::from_utf8(&bytes[..end])
                {
                    self.tags |= classify(text);
                }
            }
        } else {
            self.tags |= classify(&session.function(link.target).name);
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
pub struct Map {
    pub rows: Vec<Row>,
    pub limited: bool,
    #[serde(skip)]
    pub counts: [usize; 10],
    #[serde(skip)]
    pub edges: BTreeMap<(usize, usize), usize>,
    #[serde(skip)]
    pub shared: Vec<(u64, usize)>,
    #[serde(skip)]
    pub gaps: usize,
    #[serde(skip)]
    pub clusters: Vec<(u64, usize)>,
}
impl Map {
    pub fn build(mut rows: Vec<Row>, limited: bool) -> Self {
        rows.sort_unstable_by_key(|r| r.entry);
        let mut map = Self {
            rows,
            limited,
            ..Default::default()
        };
        let mut data: HashMap<u64, (u64, usize)> = HashMap::new();
        let mut called = HashMap::new();
        for row in &map.rows {
            map.gaps += usize::from(row.partial);
            for (i, n) in map.counts.iter_mut().enumerate() {
                *n += usize::from(row.tags & (1 << i) != 0);
            }
            for &(_, target, is_data, _) in &row.links {
                {
                    let v = if is_data { &mut data } else { &mut called }
                        .entry(target)
                        .or_insert((row.entry, 1));
                    if v.0 != row.entry {
                        v.0 = row.entry;
                        v.1 += 1;
                    }
                }
                if !is_data
                    && row.tags != 0
                    && let Some(to) = map.row(target)
                    && to.tags != 0
                {
                    let pair = (row.group() as usize, to.group() as usize);
                    if pair.0 != pair.1 && pair.0 < TOPICS.len() && pair.1 < TOPICS.len() {
                        *map.edges.entry(pair).or_default() += 1;
                    }
                }
            }
        }
        map.clusters = called
            .into_iter()
            .filter(|(_, (_, n))| *n >= 2)
            .map(|(a, (_, n))| (a, n))
            .collect();
        map.clusters
            .sort_by_key(|&(a, n)| (std::cmp::Reverse(n), a));
        map.clusters.truncate(100);
        map.shared = data
            .into_iter()
            .filter(|(_, (_, n))| *n > 1)
            .map(|(a, (_, n))| (a, n))
            .collect();
        map.shared.sort_by_key(|&(a, n)| (std::cmp::Reverse(n), a));
        map
    }
    pub fn row(&self, a: u64) -> Option<&Row> {
        self.rows
            .binary_search_by_key(&a, |r| r.entry)
            .ok()
            .map(|i| &self.rows[i])
    }
    pub fn read(path: &std::path::Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        if file.metadata().ok()?.len() > 256 * 1024 * 1024 {
            return None;
        }
        let m: Self = serde_json::from_reader(BufReader::new(file)).ok()?;
        Some(Self::build(m.rows, m.limited))
    }
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut out = BufWriter::new(opts.open(&tmp)?);
        let result = serde_json::to_writer(&mut out, self)
            .map_err(std::io::Error::other)
            .and_then(|_| out.flush())
            .and_then(|_| std::fs::rename(&tmp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }
}
pub fn cache_path(hash: &str) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|root| {
            PathBuf::from(root)
                .join(".uda/maps")
                .join(format!("{hash}-v1.json"))
        })
}
fn short(s: &str) -> &str {
    &s[..s.floor_char_boundary(s.len().min(120))]
}
pub fn overview(d: &Document) -> Value {
    let Some(m) = &d.analysis.map else {
        return json!({"status":d.analysis.status,"ready":false});
    };
    json!({"analyzed":m.rows.len(),"limited":m.limited,"graph_gaps":m.gaps,"opened":d.analysis.opened.len(),
        "topic_hints":TOPICS.iter().zip(m.counts).map(|(t,n)|(t.0,n)).collect::<Vec<_>>(),
        "topic_calls":m.edges.iter().map(|(&(a,b),n)|(TOPICS[a].0,TOPICS[b].0,n)).collect::<Vec<_>>(),
        "common_callees":m.clusters.iter().take(24).map(|(a,n)|(format!("{a:#x}"),n)).collect::<Vec<_>>(),
        "shared_data":m.shared.iter().take(32).map(|(a,n)|(format!("{a:#x}"),n)).collect::<Vec<_>>()})
}
#[derive(Default)]
pub struct Search {
    pub query: String,
    words: Vec<String>,
    mask: u16,
    next: usize,
    done: bool,
    pub hits: Vec<(u32, u64)>,
    pub offset: usize,
    neighbors: Option<(u64, BTreeMap<(u64, bool), u32>)>,
}
impl Search {
    pub fn related(d: &Document, entry: u64, offset: usize) -> Self {
        let mut weights = BTreeMap::new();
        if let Some(row) = d.analysis.map.as_ref().and_then(|m| m.row(entry)) {
            for &(_, t, data, _) in &row.links {
                let count = d.analysis.incoming(t).len().max(1) as u32;
                weights.insert(
                    (t, data),
                    if data { 2048 } else { 1024 } / (1 + count.ilog2()),
                );
            }
        }
        Self {
            query: format!("Related to {entry:#x}"),
            neighbors: Some((entry, weights)),
            offset,
            ..Default::default()
        }
    }
    fn overlap(&self, r: &Row) -> BTreeMap<u64, u32> {
        let mut matches = BTreeMap::new();
        if let Some((entry, weights)) = &self.neighbors
            && *entry != r.entry
        {
            for &(_, t, data, _) in &r.links {
                if let Some(&w) = weights.get(&(t, data)) {
                    matches.insert(t, w);
                }
            }
        }
        matches
    }
    pub fn new(q: String, offset: usize) -> Self {
        let words = q
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| {
                s.len() >= 2
                    && !matches!(
                        *s,
                        "where"
                            | "the"
                            | "is"
                            | "and"
                            | "or"
                            | "with"
                            | "from"
                            | "function"
                            | "how"
                            | "does"
                    )
            })
            .map(str::to_owned)
            .collect();
        let mut mask = classify(&q);
        for (i, (name, _)) in TOPICS.iter().enumerate() {
            if q.to_lowercase().contains(&name.to_lowercase()) {
                mask |= 1 << i;
            }
        }
        Self {
            query: q,
            mask,
            words,
            offset,
            ..Default::default()
        }
    }
    pub fn poll(&mut self, d: &Document) -> bool {
        let Some(map) = &d.analysis.map else {
            return true;
        };
        if self.done {
            return true;
        }
        let edge = self.query.split_once(" → ").and_then(|(a, b)| {
            Some((
                TOPICS.iter().position(|t| t.0 == a)? as u32,
                TOPICS.iter().position(|t| t.0 == b)? as u32,
            ))
        });
        let shared = self
            .query
            .strip_prefix('@')
            .and_then(|v| u64::from_str_radix(v, 16).ok());
        let start = Instant::now();
        while let Some(row) = map.rows.get(self.next) {
            let a = row.entry;
            let opened = d.analysis.opened.contains_key(&a);
            let status = match self.query.as_str() {
                "unexplored" => Some(!opened),
                "partial" => Some(row.partial || d.analysis.opened.get(&a) == Some(&true)),
                "opened" => Some(opened),
                _ => None,
            };
            let mut score = (row.tags & self.mask).count_ones() * 5;
            if self.neighbors.is_some() {
                score = self.overlap(row).values().sum();
            } else if let Some((from, to)) = edge {
                score = u32::from(
                    row.group() == from
                        && row.links.iter().any(|(_, target, data, _)| {
                            !*data && map.row(*target).is_some_and(|r| r.group() == to)
                        }),
                );
            } else if let Some(target) = shared {
                score = u32::from(row.links.iter().any(|(_, t, _, _)| *t == target));
            } else if let Some(filter) = status {
                score = u32::from(filter);
            } else if self.query.is_empty() {
                score = 1;
            } else if self.words.len() != 1
                || !TOPICS
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(&self.query))
            {
                let matches = |text: &str| {
                    let text = short(text).to_lowercase();
                    self.words
                        .iter()
                        .filter(|w| text.contains(w.as_str()))
                        .count() as u32
                };
                score += matches(&d.describe(a)) * 8;
                for &(_, target, is_data, _) in &row.links {
                    if is_data {
                        if let Some(i) = d.string_index(target) {
                            score += matches(&d.strings[i].text) * 4;
                        }
                    } else if let Some(i) = d.analysis.function_at(target) {
                        score += matches(&d.analysis.functions[i].full) * 2;
                    }
                }
            }
            if score > 0 {
                self.hits.push((score, a));
            }
            self.next += 1;
            if self.next.is_multiple_of(64) && start.elapsed() > Duration::from_millis(2) {
                return false;
            }
        }
        self.done = true;
        self.hits
            .sort_unstable_by_key(|&(s, a)| (std::cmp::Reverse(s), a));
        true
    }
    pub fn results(&self, d: &Document) -> Value {
        let Some(map) = &d.analysis.map else {
            return overview(d);
        };
        let results=self.hits.iter().skip(self.offset).take(12).filter_map(|(_,a)|{
            let r=map.row(*a)?;
            Some(json!({"shared_targets":self.overlap(r).keys().map(|t|format!("{t:#x}")).collect::<Vec<_>>(),"address":format!("{a:#x}"),"name":short(&d.describe(*a)),"topic_hints":topics(r.tags),"partial":r.partial || d.analysis.opened.get(a) == Some(&true),"blocks":r.blocks,"omitted":r.extra+r.links.len().saturating_sub(5),
                "references":r.links.iter().take(5).map(|(pc,t,data,inferred)|json!([format!("{pc:#x}"),format!("{t:#x}"),short(&d.describe(*t)),if *data{"data"}else{"call"},inferred])).collect::<Vec<_>>() }))
        }).collect::<Vec<_>>();
        json!({"matches":self.hits.len(),"results":results,"limited":map.limited})
    }
}

#[derive(Default)]
pub struct Explorer {
    text: String,
    search: Option<Search>,
    selected: Option<u64>,
    revision: (u64, u64),
}
impl Explorer {
    pub fn show(&mut self, ui: &mut Ui, d: &mut Document) -> Option<String> {
        let Some(m) = &d.analysis.map else {
            ui.label("Building the program map…");
            ui.small(&d.analysis.status);
            return None;
        };
        let mut question = None;
        let mut jump = None;
        let mut query = None;
        let count = m.rows.len();
        let revision = (d.book.revision, d.analysis.visit_revision);
        if self.revision != revision {
            self.revision = revision;
            if let Some((entry, _)) = self.search.as_ref().and_then(|s| s.neighbors.as_ref()) {
                self.search = Some(Search::related(d, *entry, 0))
            } else {
                self.search = None;
            }
        }
        ui.horizontal(|ui| {
            if ui.link("Program map").clicked() {
                self.text.clear();
                self.selected = None;
                self.search = None;
            }
            ui.label(format!("{count} functions"));
            if m.limited {
                ui.colored_label(GOLD, "Limited");
            }
        });
        let field = ui.add(
            TextEdit::singleline(&mut self.text)
                .id(Id::new(("text_field", "behavior")))
                .desired_width(f32::INFINITY)
                .hint_text("Search behavior, strings or names"),
        );
        if field.changed() {
            self.selected = None;
            self.search = None;
        }
        ui.horizontal_wrapped(|ui| {
            for (title, key) in [
                ("Unexplored", "unexplored"),
                ("Partial", "partial"),
                ("Opened", "opened"),
            ] {
                if ui.selectable_label(self.text == key, title).clicked() {
                    query = Some(key.to_string());
                }
            }
        });
        ui.separator();
        ScrollArea::vertical().id_salt(("architecture",self.selected,&self.text)).auto_shrink([false,false]).show(ui,|ui|{
            if let Some(row)=self.selected.and_then(|a|m.row(a)){
                if ui.link("← Results").clicked(){self.selected=None;}
                ui.strong(d.describe(row.entry));
                ui.label(format!("{:#x}   ·   {} blocks",row.entry,row.blocks));
                ui.horizontal(|ui|{
                    if ui.button("Decompile").clicked(){jump=Some(Position{address:row.entry,view:View::Pseudocode});}
                    if ui.button("Investigate").clicked(){question=Some(format!("Investigate {:#x}. Verify the behavior suggested by its callees and data references. Cite instructions and flag uncertain edges.",row.entry));}
                });
                if ui.link("Find related functions").clicked(){
                    let similar=Search::related(d,row.entry,0);
                    self.text=similar.query.clone();self.search=Some(similar);self.selected=None;
                }
                let common=self.search.as_ref().map(|q|q.overlap(row)).unwrap_or_default();
                for t in common.keys(){ui.colored_label(TEAL,format!("Shared  {t:#x}  {}",d.describe(*t)));}
                ui.small(topics(row.tags).join("  ·  "));
                if row.partial{ui.colored_label(GOLD,"Incomplete graph or unresolved calls");}
                ui.separator();
                if d.analysis.opened.get(&row.entry) == Some(&true) {
                    ui.colored_label(GOLD, "Last decompilation reported warnings");
                }
                ui.strong("Callers");
                let mut seen=std::collections::BTreeSet::new();
                for link in d.analysis.incoming(row.entry).iter().take(100){
                    if link.kind=="Branch"||link.kind=="Case"||!seen.insert(link.function){continue}
                    if ui.link(format!("{}  {}",link.kind,d.describe(link.function))).clicked(){self.selected=Some(link.function);}
                }
                if seen.is_empty(){ui.small("No callers indexed");}
                ui.strong("Calls and data");
                for &(pc,t,is_data,inferred) in &row.links{
                    ui.horizontal(|ui|{
                        if ui.link(format!("{pc:#x}")).clicked(){jump=Some(Position{address:pc,view:View::Assembly});}
                        let label=format!("{}{}  {}",if is_data{"data"}else{"call"},if inferred{"?"}else{""},d.describe(t));
                        if ui.add(Button::selectable(false,&label).truncate()).on_hover_text(&label).clicked(){
                            if !is_data&&m.row(t).is_some(){self.selected=Some(t);}else{jump=Some(Position{address:t,view:View::Assembly});}
                        }
                    });
                    if is_data&&d.analysis.incoming(t).len()>1&&ui.link("Find other users").clicked(){query=Some(format!("@{t:x}"));}
                }
                if row.extra!=0{ui.small(format!("{} more references in the full index",row.extra));}
            }else if self.text.is_empty(){
                ui.strong("Subsystem hints");
                ui.small("Based on names, calls and strings. Groups overlap.");
                let max=m.counts.iter().max().copied().unwrap_or(1).max(1);
                for (i,&n) in m.counts.iter().enumerate(){
                    if n==0{continue}
                    let (r,response)=ui.allocate_exact_size(vec2(ui.available_width(),26.),Sense::click());
                    let p=ui.painter();
                    p.rect_filled(r,3.,if response.hovered(){SEL}else{BAR});
                    p.rect_filled(Rect::from_min_size(r.left_bottom()-vec2(0.,3.),vec2(r.width()*n as f32/max as f32,3.)),0.,TEAL);
                    p.text(r.left_center()+vec2(7.,-1.),Align2::LEFT_CENTER,TOPICS[i].0,FontId::proportional(13.),TEXT);
                    p.text(r.right_center()-vec2(8.,1.),Align2::RIGHT_CENTER,n,FontId::monospace(12.),DIM);
                    if response.clicked(){query=Some(TOPICS[i].0.into());}
                }
                ui.separator();
                ui.strong("Calls between primary groups");
                for (&(a,b),n) in &m.edges{
                    if ui.link(format!("{} → {}    {n}",TOPICS[a].0,TOPICS[b].0)).clicked(){query=Some(format!("{} → {}",TOPICS[a].0,TOPICS[b].0));}
                }
                if m.edges.is_empty(){ui.small("No cross-group calls observed");}
                ui.separator();
                if !m.clusters.is_empty(){ui.strong("Common callees");}
                for &(a,n) in m.clusters.iter().take(16){
                    if ui.link(format!("{n} callers   {}",d.describe(a))).clicked(){query=Some(format!("@{a:x}"));}
                }
                ui.strong("Shared data");
                for &(a,n) in m.shared.iter().take(40){
                    if ui.link(format!("{n} functions   {}",d.describe(a))).clicked(){query=Some(format!("@{a:x}"));}
                }
                if m.shared.is_empty(){ui.small("No shared data observed");}
            }else{
                let search=self.search.get_or_insert_with(||Search::new(self.text.clone(),0));
                if !search.poll(d){ui.spinner();ui.ctx().request_repaint();return}
                ui.small(format!("{} matches",search.hits.len()));
                for &(_,a) in search.hits.iter().skip(search.offset).take(60){
                    let label=format!("{a:#x}   {}",d.describe(a));
                    if ui.add_sized([ui.available_width(),24.],Button::selectable(false,&label).truncate()).on_hover_text(&label).clicked(){self.selected=Some(a);}
                }
                ui.horizontal(|ui|{
                    if search.offset>0&&ui.button("Previous").clicked(){search.offset=search.offset.saturating_sub(60);}
                    if search.hits.len()>search.offset+60&&ui.button("Next").clicked(){search.offset+=60;}
                });
            }
        });
        if let Some(s) = query {
            self.text = s;
            self.selected = None;
            self.search = None;
        }
        if let Some(p) = jump
            && let Err(e) = d.navigate(p)
        {
            ui.colored_label(NUMBER, e);
        }
        question
    }
}
