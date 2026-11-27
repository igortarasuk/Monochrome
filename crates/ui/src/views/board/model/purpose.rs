use mono_core::domain::TaskId;

use super::{BoardModel, Effect};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub(crate) task: TaskId,
    pub(crate) text: String,
    pub(super) stored: String,
}

impl Draft {
    pub(crate) fn dirty(&self) -> bool {
        self.text != self.stored
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Saving {
    pub(super) writing: String,
    pub(super) next: Option<String>,
}

impl BoardModel {
    #[cfg(test)]
    pub(crate) fn saving(&self, task: TaskId) -> bool {
        self.saves.contains_key(&task)
    }

    pub(super) fn flush(&mut self) -> Vec<Effect> {
        let Some(d) = &self.draft else {
            return Vec::new();
        };
        if !d.dirty() {
            return Vec::new();
        }
        let (task, text) = (d.task, d.text.clone());
        if let Some(s) = self.saves.get_mut(&task) {
            if s.writing != text {
                s.next = Some(text);
            }
            return Vec::new();
        }
        self.saves.insert(
            task,
            Saving {
                writing: text.clone(),
                next: None,
            },
        );
        vec![Effect::SavePurpose { task, text }]
    }

    pub(super) fn fresh_draft(&mut self, task: TaskId, purpose: String) {
        let text = self.saves.get(&task).map_or_else(
            || purpose.clone(),
            |s| s.next.clone().unwrap_or_else(|| s.writing.clone()),
        );
        self.draft = Some(Draft {
            task,
            text,
            stored: purpose,
        });
        self.draft_epoch += 1;
    }

    pub(super) fn sync_draft(&mut self) {
        let Some(sel) = self.selected else { return };
        let Some(purpose) = self
            .live()
            .and_then(|d| d.task(&sel).map(|t| t.task.purpose.clone()))
        else {
            return;
        };
        let busy = self.saves.contains_key(&sel);
        match &mut self.draft {
            Some(d) if d.task == sel => {
                if busy {
                    return;
                }
                if d.text == d.stored && d.text != purpose {
                    d.text.clone_from(&purpose);
                    self.draft_epoch += 1;
                }
                d.stored = purpose;
            }
            _ => self.fresh_draft(sel, purpose),
        }
    }

    pub(super) fn edited(&mut self, text: String) {
        if let Some(d) = &mut self.draft {
            d.text = text;
        }
    }

    pub(super) fn saved(
        &mut self,
        task: TaskId,
        text: &str,
        result: Result<(), String>,
    ) -> Vec<Effect> {
        let next = self.saves.remove(&task).and_then(|s| s.next);
        if let Err(e) = result {
            self.say(format!("purpose not saved: {e}"), true);
            return Vec::new();
        }
        if let Some(d) = &mut self.draft
            && d.task == task
        {
            text.clone_into(&mut d.stored);
        }
        let mut fx = Vec::new();
        if let Some(n) = next.filter(|n| n != text) {
            self.saves.insert(
                task,
                Saving {
                    writing: n.clone(),
                    next: None,
                },
            );
            fx.push(Effect::SavePurpose { task, text: n });
        }
        fx.push(self.reload());
        fx
    }
}
