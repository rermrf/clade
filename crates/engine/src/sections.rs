//! Immutable section occurrences. Offsets are half-open UTF-8 byte ranges in
//! the original, not the LF view used to obtain CommonMark block boundaries.
use comrak::{Arena, Options, nodes::NodeValue, parse_document};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub sid: String,
    pub parent: Option<String>,
    pub level: u8,
    pub title: String,
    pub start: usize,
    pub body: usize,
    pub end: usize,
    pub subtree_end: usize,
    pub via: String,
    pub score: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outline {
    pub algorithm: u8,
    pub high_water: u64,
    pub sections: Vec<Section>,
    pub retired: Vec<String>,
}

impl Outline {
    pub fn find(&self, sid: &str) -> Result<&Section> {
        self.sections
            .iter()
            .find(|s| s.sid == sid)
            .ok_or("unknown_section")
    }
    pub fn path(&self, s: &Section) -> Vec<&str> {
        let mut titles = Vec::new();
        let mut next = self.find(&s.sid).ok();
        while let Some(item) = next {
            if item.level == 0 || titles.len() == 6 {
                break;
            }
            titles.push(item.title.as_str());
            next = item.parent.as_deref().and_then(|p| self.find(p).ok());
        }
        titles.reverse();
        titles
    }
}

fn blocks(text: &str) -> Result<(Vec<Section>, Vec<usize>)> {
    if text.trim().is_empty() || text.len() > 65536 || text.contains('\0') {
        return Err("invalid_text");
    }
    let mut starts = vec![0];
    let mut lf = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\r' => {
                let pair = chars.next_if(|(_, ch)| *ch == '\n').is_some();
                lf.push('\n');
                starts.push(i + 1 + usize::from(pair));
            }
            '\n' => {
                lf.push(c);
                starts.push(i + 1);
            }
            _ => lf.push(c),
        }
    }
    starts.push(text.len());
    let arena = Arena::new();
    let root = parse_document(&arena, &lf, &Options::default());
    let mut sections = vec![Section {
        sid: "s0".into(),
        parent: None,
        level: 0,
        title: String::new(),
        start: 0,
        body: 0,
        end: text.len(),
        subtree_end: text.len(),
        via: "preamble".into(),
        score: None,
    }];
    let mut parents = vec![0];
    let mut stack: Vec<usize> = vec![0];
    for child in root.children() {
        let node = child.data();
        let NodeValue::Heading(h) = &node.value else {
            continue;
        };
        let pos = node.sourcepos;
        let start = starts[pos.start.line - 1];
        let body = *starts.get(pos.end.line).ok_or("invalid_heading")?;
        let raw = text.get(start..body).ok_or("invalid_heading")?;
        let mut title = String::new();
        for part in child.descendants().skip(1) {
            match &part.data().value {
                NodeValue::Text(t) => title.push_str(t),
                NodeValue::Code(c) => title.push_str(&c.literal),
                NodeValue::LineBreak | NodeValue::SoftBreak => title.push(' '),
                _ => {}
            }
        }
        if title.is_empty() {
            title = raw.trim().to_string();
        }
        let prev = sections.last_mut().ok_or("invalid_heading")?;
        prev.end = start;
        if prev.level == 0 {
            prev.subtree_end = start;
        }
        while stack.len() > 1 && sections[stack[stack.len() - 1]].level >= h.level {
            let top = stack.pop().ok_or("invalid_heading")?;
            sections[top].subtree_end = start;
        }
        parents.push(stack[stack.len() - 1]);
        stack.push(sections.len());
        sections.push(Section {
            sid: String::new(),
            parent: None,
            level: h.level,
            title,
            start,
            body,
            end: text.len(),
            subtree_end: text.len(),
            via: "new".into(),
            score: None,
        });
    }
    Ok((sections, parents))
}

fn key(s: &Section) -> (u8, String) {
    (
        s.level,
        s.title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
    )
}

fn grams(text: &str) -> BTreeMap<(char, char), u32> {
    let mut result = BTreeMap::new();
    let mut prev = None;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        if let Some(p) = prev {
            *result.entry((p, c)).or_default() += 1;
        }
        prev = Some(c);
    }
    result
}

// Multiset Dice, in thousandths. Empty or very short bodies cannot support a rename.
fn similarity(a: &str, b: &str) -> u16 {
    let a = grams(a);
    let b = grams(b);
    let len = |m: &BTreeMap<_, u32>| m.values().sum::<u32>();
    if len(&a).min(len(&b)) < 4 {
        return 0;
    }
    let shared: u32 = a
        .iter()
        .map(|(k, v)| (*v).min(b.get(k).copied().unwrap_or(0)))
        .sum();
    (2000 * shared / (len(&a) + len(&b))) as u16
}

fn best(mut pairs: Vec<(u16, usize)>) -> Option<(u16, usize)> {
    pairs.sort_unstable_by(|a, b| b.cmp(a));
    let first = *pairs.first()?;
    (first.0 >= 600 && pairs.get(1).is_none_or(|second| first.0 >= second.0 + 100)).then_some(first)
}

fn inherit(old: &Outline, original: &str, new: &mut [Section], parents: &[usize], text: &str) {
    // Resolve an entire sibling group at a time, never greedily consume a tie.
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, p) in parents.iter().enumerate().skip(1) {
        groups.entry(*p).or_default().push(i);
    }
    let mut by_parent: BTreeMap<Option<&str>, Vec<&Section>> = BTreeMap::new();
    for s in old.sections.iter().skip(1) {
        by_parent.entry(s.parent.as_deref()).or_default().push(s);
    }
    for (parent, indices) in groups {
        let parent_id = (parent != 0).then(|| new[parent].sid.clone());
        let Some(prior) = by_parent.get(&parent_id.as_deref()) else {
            continue;
        };
        let mut old_keys: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for (j, s) in prior.iter().enumerate() {
            old_keys.entry(key(s)).or_default().push(j);
        }
        for &i in &indices {
            *counts.entry(key(&new[i])).or_insert(0) += 1;
        }
        let mut anchors = BTreeMap::new();
        for &i in &indices {
            let k = key(&new[i]);
            let matches = old_keys.get(&k).map(Vec::as_slice).unwrap_or(&[]);
            if matches.len() > 1 || counts[&k] > 1 {
                new[i].via = "ambiguous".into();
                continue;
            }
            if let [j] = matches {
                let s = prior[*j];
                let a = &original[s.body..s.end];
                let b = &text[new[i].body..new[i].end];
                if a.len().min(b.len()) > 32 && a != b && similarity(a, b) < 200 {
                    new[i].via = "rewritten".into();
                    continue;
                }
                anchors.insert(i, *j);
                new[i].sid = s.sid.clone();
                new[i].via = "path".into();
            }
        }
        let mut forward: BTreeMap<usize, Vec<_>> = BTreeMap::new();
        let mut reverse: BTreeMap<usize, Vec<_>> = BTreeMap::new();
        for &i in &indices {
            // Ambiguous siblings still compete against an otherwise unique rename.
            if new[i].via == "path" {
                continue;
            }
            let left = anchors.range(..i).next_back().map_or(0, |(_, j)| j + 1);
            let right = anchors.range(i..).next().map_or(prior.len(), |(_, j)| *j);
            if left > right || right - left > 16 || indices.len() > 512 {
                new[i].via = "unresolved".into();
                continue;
            }
            for (j, s) in prior.iter().enumerate().take(right).skip(left) {
                if s.level != new[i].level {
                    continue;
                }
                let score = similarity(&original[s.body..s.end], &text[new[i].body..new[i].end]);
                forward.entry(i).or_default().push((score, j));
                reverse.entry(j).or_default().push((score, i));
            }
        }
        for (i, choices) in forward {
            if new[i].via == "new"
                && let Some((score, j)) = best(choices)
                && old_keys[&key(prior[j])].len() == 1
                && !counts.contains_key(&key(prior[j]))
                && best(reverse[&j].clone()) == Some((score, i))
            {
                new[i].sid = prior[j].sid.clone();
                new[i].score = Some(score);
                new[i].via = "local_dice".into();
            } else if new[i].via == "new" {
                new[i].via = "unresolved".into();
            }
        }
    }
}

/// A body-only patch must preserve every heading and all other sections verbatim.
pub fn derive(
    text: &str,
    old: Option<(&str, &Outline)>,
    explicit: Option<&str>,
) -> Result<Outline> {
    let (mut sections, parents) = blocks(text)?;
    let mut high_water = 0;
    let mut retired = vec![];
    if let Some((original, prior)) = old {
        high_water = prior.high_water;
        if let Some(target) = explicit {
            prior.find(target)?;
            if prior.sections.len() != sections.len() {
                return Err("structure_changed");
            }
            for (a, b) in prior.sections.iter().zip(&mut sections) {
                let before = &original[a.start..a.body];
                let after = &text[b.start..b.body];
                let eof_separator = a.sid == target
                    && a.level > 0
                    && a.body == original.len()
                    && !before.ends_with(['\r', '\n'])
                    && matches!(after.strip_prefix(before), Some("\r\n" | "\n" | "\r"));
                if a.level != b.level
                    || (before != after && !eof_separator)
                    || (a.sid != target && original[a.body..a.end] != text[b.body..b.end])
                {
                    return Err("structure_changed");
                }
                b.sid = a.sid.clone();
                b.via = "explicit".into();
            }
        } else {
            inherit(prior, original, &mut sections, &parents, text);
        }
        let kept: BTreeSet<_> = sections.iter().map(|s| &s.sid).collect();
        retired = prior
            .sections
            .iter()
            .filter(|s| !kept.contains(&s.sid))
            .map(|s| s.sid.clone())
            .collect();
    }
    for i in 1..sections.len() {
        if sections[i].sid.is_empty() {
            high_water += 1;
            sections[i].sid = format!("s{high_water}");
        }
        if parents[i] != 0 {
            sections[i].parent = Some(sections[parents[i]].sid.clone());
        }
    }
    Ok(Outline {
        algorithm: 1,
        sections,
        high_water,
        retired,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Note,
    Rfc,
    Plan,
}

pub fn validate(kind: Kind, outline: &Outline, text: &str) -> Result<()> {
    let body = |title: &str| -> Result<&str> {
        let mut found = outline.sections.iter().filter(|s| s.title == title);
        let Some(s) = found.next() else {
            return Err("missing_required_section");
        };
        if found.next().is_some() || text[s.body..s.end].trim().is_empty() {
            return Err("invalid_required_section");
        }
        Ok(&text[s.body..s.end])
    };
    match kind {
        Kind::Note => {}
        Kind::Rfc => {
            for title in ["非目标", "替代方案", "风险"] {
                body(title)?;
            }
        }
        Kind::Plan => {
            // Dependencies must precede their consumers. This rejects cycles as well.
            let mut tasks = BTreeSet::new();
            let valid = |s: &str, p: char| {
                s.strip_prefix(p)
                    .is_some_and(|n| n.parse::<u32>().is_ok_and(|x| x > 0 && x.to_string() == n))
            };
            for task in body("任务")?
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
            {
                let (id, deps) = task.split_once(':').ok_or("invalid_task")?;
                if !valid(id, 'T')
                    || deps.trim().is_empty()
                    || (deps.trim() != "-" && deps.split(',').any(|d| !tasks.contains(d.trim())))
                    || !tasks.insert(id)
                {
                    return Err("invalid_task");
                }
            }
            let mut checks = BTreeSet::new();
            let mut covered = BTreeSet::new();
            for criterion in body("验收")?
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
            {
                let (pair, check) = criterion.split_once(':').ok_or("invalid_check")?;
                let (id, task) = pair.split_once(' ').ok_or("invalid_check")?;
                let (action, expected) = check.split_once("=>").ok_or("invalid_check")?;
                if !valid(id, 'A')
                    || !checks.insert(id)
                    || !tasks.contains(task)
                    || action.trim().is_empty()
                    || expected.trim().is_empty()
                {
                    return Err("invalid_check");
                }
                covered.insert(task);
            }
            if covered != tasks {
                return Err("missing_check");
            }
        }
    }
    Ok(())
}
