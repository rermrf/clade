//! Project document values, not grants or executable workflow definitions.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub body: String,
    pub paths: Vec<String>,
}

mod acceptance;
mod approval;
pub mod baseline;
pub mod candidate;
mod canonical;
mod evidence;
pub mod processor;
mod profile;
pub mod service;

pub use acceptance::*;
pub use approval::*;
pub use canonical::*;
pub use evidence::*;
pub use profile::*;

type Validation<T = ()> = Result<T, &'static str>;

// Sets are transmitted in canonical order. Reject duplicates instead of
// silently changing the meaning of the submitted document.
fn ordered<T, K: Ord>(items: &[T], max: usize, key: impl Fn(&T) -> &K) -> bool {
    !items.is_empty() && items.len() <= max && items.windows(2).all(|p| key(&p[0]) < key(&p[1]))
}
