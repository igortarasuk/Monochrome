use mono_core::rules::plan_draft::{Check, Item, check, hours_of, parents_of};
use time::Date;

use super::doc::SprintDoc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Edit {
    Title(String),
    Description(String),
    Hours(u32),
    Due(Date),
    Parent(String),
    ToggleLabel(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Draft {
    pub(crate) items: Vec<Item>,
    next: u64,
}

impl Draft {
    pub(crate) fn seed_labels(&self, first: Option<&str>) -> Vec<String> {
        match self.items.last() {
            Some(last) => last.label_ids.clone(),
            None => first.map(str::to_owned).into_iter().collect(),
        }
    }

    pub(crate) fn add(&mut self, due: Option<Date>) -> String {
        self.next += 1;
        let key = format!("item-{}", self.next);
        self.items.push(Item {
            key: key.clone(),
            parent_identifier: None,
            title: String::new(),
            description: String::new(),
            estimate: 1,
            due,
            label_ids: Vec::new(),
        });
        key
    }

    pub(crate) fn add_presets(&mut self, presets: Vec<Item>, first: Option<&str>) -> usize {
        let mut added = 0;
        for mut item in presets {
            if self.items.iter().all(|i| i.key != item.key) {
                if item.label_ids.is_empty() {
                    item.label_ids = self.seed_labels(first);
                }
                self.items.push(item);
                added += 1;
            }
        }
        added
    }

    pub(crate) fn remove(&mut self, key: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.key != key);
        self.items.len() != before
    }

    pub(crate) fn edit(&mut self, key: &str, edit: Edit) -> bool {
        let Some(item) = self.items.iter_mut().find(|i| i.key == key) else {
            return false;
        };
        match edit {
            Edit::Title(t) => item.title = t,
            Edit::Description(t) => item.description = t,
            Edit::Hours(h) => item.estimate = h,
            Edit::Due(d) => item.due = Some(d),
            Edit::Parent(p) => {
                let p = p.trim();
                item.parent_identifier = (!p.is_empty()).then(|| p.to_owned());
            }
            Edit::ToggleLabel(id) => {
                if let Some(at) = item.label_ids.iter().position(|l| *l == id) {
                    item.label_ids.remove(at);
                } else {
                    item.label_ids.push(id);
                }
            }
        }
        true
    }

    pub(crate) fn drop_keys(&mut self, keys: &[String]) {
        self.items.retain(|i| !keys.contains(&i.key));
    }

    pub(crate) fn effective(&self) -> Vec<Item> {
        self.items.clone()
    }
}

pub(crate) fn verdict(doc: &SprintDoc, draft: &Draft) -> Check {
    let items = draft.effective();
    let week = doc.week_for(&items);
    check(
        &items,
        &doc.weekdays(),
        &parents_of(&week, &doc.issues),
        &hours_of(&week),
    )
}

pub(crate) fn first_problem(verdict: &Check, key: &str) -> Option<String> {
    if verdict.duplicates.contains(key) {
        return Some("already exists, not sent".to_owned());
    }
    verdict.errors.get(key)?.first().cloned()
}
