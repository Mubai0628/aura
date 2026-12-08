use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};

const REFERRERS_PER_ROUND: usize = 64;

#[derive(Default)]
pub(super) struct WikiReferences {
    referrers: BTreeMap<String, BTreeSet<String>>,
    pending: BTreeMap<String, Option<String>>,
}

impl WikiReferences {
    pub fn update(&mut self, path: &str, old: &BTreeSet<String>, new: &BTreeSet<String>) {
        for target in old.difference(new) {
            if let Some(paths) = self.referrers.get_mut(target) {
                paths.remove(path);
                if paths.is_empty() {
                    self.referrers.remove(target);
                }
            }
        }
        for target in new.difference(old) {
            self.referrers.entry(target.clone()).or_default().insert(path.to_owned());
        }
    }

    pub fn invalidate(&mut self, target: &str) {
        if self.referrers.contains_key(target) {
            self.pending.insert(target.to_owned(), None);
        }
    }

    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }

    pub fn page(&self) -> Option<(String, Vec<String>)> {
        let (target, cursor) = self.pending.first_key_value()?;
        let after = cursor.as_deref().map_or(Unbounded, Excluded);
        let paths = self
            .referrers
            .get(target)
            .into_iter()
            .flat_map(|paths| paths.range::<str, _>((after, Unbounded)))
            .take(REFERRERS_PER_ROUND)
            .cloned()
            .collect();
        Some((target.clone(), paths))
    }

    pub fn complete(&mut self, target: String, paths: &[String]) {
        if paths.len() < REFERRERS_PER_ROUND {
            self.pending.remove(&target);
        } else {
            self.pending.insert(target, paths.last().cloned());
        }
    }
}
