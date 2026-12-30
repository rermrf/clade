//! Deterministic corpus-local random indexing. Each chunk contributes a sparse
//! signed context vector to its terms. Reusing the same learned postings for
//! queries allows co-occurring terms to be neighbours without an external model.
use crate::model::SearchMode;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MODEL: &str = "ri384-cjk2-v1";
pub type Postings = BTreeMap<String, Vec<usize>>;

pub fn tokens(input: &str) -> Vec<String> {
    fn latin(s: &str, tokens: &mut Vec<String>) {
        let mut word = String::new();
        let mut lower = false;
        for c in s.chars() {
            if ((c.is_uppercase() && lower) || c == '_') && !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            if c != '_' {
                word.extend(c.to_lowercase());
            }
            lower = c.is_lowercase();
        }
        if !word.is_empty() {
            tokens.push(word);
        }
        if s.contains('_') || s.chars().skip(1).any(char::is_uppercase) {
            tokens.push(s.to_lowercase());
        }
    }
    let mut out = vec![];
    let mut word = String::new();
    let mut prev = None;
    for c in input.chars().chain([' ']) {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
            prev = None;
            continue;
        }
        if !word.is_empty() {
            latin(&word, &mut out);
            word.clear();
        }
        if c.is_alphanumeric() {
            out.push(c.to_string());
            if let Some(p) = prev {
                out.push(format!("{p}{c}"));
            }
            prev = Some(c);
        } else {
            prev = None;
        }
    }
    out.retain(|s| s.len() <= 80 && s != "_");
    out
}

pub fn learn(chunks: &[Vec<String>]) -> Postings {
    let mut model = Postings::new();
    for (i, terms) in chunks.iter().enumerate() {
        for term in terms {
            let cells = model.entry(term.clone()).or_default();
            if cells.last() != Some(&i) && cells.len() <= 64 {
                cells.push(i);
            }
        }
    }
    // Do not expand corpus-wide boilerplate into unbounded candidate lists.
    model.retain(|_, v| v.len() <= 64);
    model
}

fn project(vector: &mut [f32], mut seed: u64, weight: f32) {
    for _ in 0..8 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let cell = ((seed >> 32) as usize) % vector.len();
        vector[cell] += if seed & 0x80000000 == 0 {
            weight
        } else {
            -weight
        };
    }
}

pub fn embed(terms: &[String], model: &Postings) -> Vec<f32> {
    let mut v = vec![0.0f32; 384];
    for term in terms.iter().collect::<BTreeSet<_>>() {
        let seed = term.bytes().fold(14695981039346656037u64, |a, b| {
            (a ^ u64::from(b)).wrapping_mul(1099511628211)
        });
        project(&mut v, seed, 0.25);
        if let Some(contexts) = model.get(term) {
            let scale = 1.0 / contexts.len() as f32;
            for &i in contexts {
                project(&mut v, i as u64, scale);
            }
        }
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

#[derive(Deserialize)]
pub struct Hit {
    ordinal: usize,
    score: f32,
}
#[derive(Deserialize)]
pub struct Lists {
    lexical: Vec<Hit>,
    dense: Vec<Hit>,
}

pub fn rank(mut lists: Lists, mode: SearchMode, short: bool) -> Vec<(usize, f64)> {
    let mut scores = BTreeMap::new();
    for (hits, dense) in [(&mut lists.lexical, false), (&mut lists.dense, true)] {
        hits.sort_by(|a, b| {
            let order = a.score.total_cmp(&b.score);
            (if dense { order } else { order.reverse() }).then(a.ordinal.cmp(&b.ordinal))
        });
        let preference = if mode == SearchMode::Hybrid && short != dense {
            1.2
        } else {
            1.0
        };
        for (i, hit) in hits.iter().enumerate() {
            *scores.entry(hit.ordinal).or_insert(0.0f64) += preference / (60 + i) as f64;
        }
    }
    let mut sorted: Vec<_> = scores.into_iter().collect();
    sorted.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.cmp(b)));
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_terms_and_shared_contexts() {
        let terms = tokens("导出 exportFilteredTasks x_id");
        for t in [
            "导出",
            "exportfilteredtasks",
            "export",
            "filtered",
            "tasks",
            "x_id",
            "id",
        ] {
            assert!(terms.contains(&t.to_owned()));
        }
        let m = learn(&[terms, tokens("database migration")]);
        let query = embed(&tokens("导出"), &m);
        let dot = |s: &str| {
            query
                .iter()
                .zip(embed(&tokens(s), &m))
                .map(|(a, b)| a * b)
                .sum::<f32>()
        };
        assert!(dot("filtered") > dot("migration"));
    }
    #[test]
    fn rank_fuses_ordinals_not_raw_scores() {
        let hit = |ordinal, score| Hit { ordinal, score };
        let lists = Lists {
            lexical: vec![hit(1, 1000.), hit(2, 1.)],
            dense: vec![hit(3, 0.), hit(2, 0.3)],
        };
        assert_eq!(rank(lists, SearchMode::Hybrid, true)[0].0, 2);
    }
}
