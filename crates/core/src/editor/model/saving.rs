use super::{
    DiskStamp, EditorModel, Encoding, External, Format, LineEnding, LoadError, Path, Range, Rope,
    Stamping, TrailingNewline, encode_to, read_text, reload_patch, stamp_file, stamp_now,
    unencodable, write_atomic,
};

#[derive(Clone, Debug)]
pub struct SaveJob {
    text: Rope,
    encoding: Encoding,
    eol: LineEnding,
    step: u64,
    expect: Option<DiskStamp>,
    force: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SaveError {
    #[error("changed on disk since it was opened: not overwritten")]
    ChangedOnDisk,
    #[error("{0}")]
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveDone {
    step: u64,
    format: (Encoding, LineEnding),
    outcome: Result<DiskStamp, SaveError>,
}

impl SaveJob {
    pub fn run(self, path: &Path) -> SaveDone {
        let outcome = (|| {
            if let Some(why) = unencodable(&self.text, self.encoding) {
                return Err(SaveError::Failed(why));
            }
            if !self.force {
                if matches!(stamp_file(path), Err(LoadError::NotRegular)) {
                    return Err(SaveError::ChangedOnDisk);
                }
                let now = stamp_now(path).map_err(SaveError::Failed)?;
                if now.is_some() && now != self.expect {
                    return Err(SaveError::ChangedOnDisk);
                }
            }
            let mut stamp = None;
            write_atomic(path, |out| {
                let mut w = Stamping::new(out);
                encode_to(&self.text, self.encoding, self.eol, &mut w)?;
                stamp = Some(w.stamp.finish());
                Ok(())
            })
            .map_err(|e| SaveError::Failed(format!("{}: {e}", path.display())))?;
            stamp.ok_or_else(|| SaveError::Failed("nothing was written".into()))
        })();
        SaveDone {
            step: self.step,
            format: (self.encoding, self.eol),
            outcome,
        }
    }

    pub fn lost(&self) -> SaveDone {
        SaveDone {
            step: self.step,
            format: (self.encoding, self.eol),
            outcome: Err(SaveError::Failed("the save stopped".into())),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CheckJob {
    generation: u64,
    expect: Option<DiskStamp>,
    reload: bool,
    text: Rope,
    version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Fresh {
    format: Format,
    patch: Option<(Range<usize>, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Disk {
    Gone,
    Read(DiskStamp, Option<Result<Fresh, LoadError>>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckEnd {
    Done,
    Refused(String),
    Again { reload: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    generation: u64,
    reload: bool,
    version: u64,
    disk: Disk,
}

impl CheckJob {
    pub fn run(self, path: &Path) -> Checked {
        let gone = |e: &LoadError| matches!(e, LoadError::Io(_)) && !path.exists();
        let disk = match stamp_file(path) {
            Ok(stamp) if Some(stamp) == self.expect => Disk::Read(stamp, None),
            Ok(stamp) => match read_text(path) {
                Ok((text, format, read)) => Disk::Read(
                    read,
                    Some(Ok(Fresh {
                        patch: reload_patch(&self.text, &text),
                        format,
                    })),
                ),
                Err(e) if gone(&e) => Disk::Gone,
                Err(LoadError::Binary) => Disk::Read(stamp, Some(Err(LoadError::Binary))),
                Err(e) => Disk::Failed(e.to_string()),
            },
            Err(e) if gone(&e) => Disk::Gone,
            Err(e) => Disk::Failed(e.to_string()),
        };
        Checked {
            generation: self.generation,
            reload: self.reload,
            version: self.version,
            disk,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reaction {
    Ignore,
    Same,
    Reload,
    Ask(External),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Facts {
    pub(super) dirty: bool,
    pub(super) saving: bool,
    pub(super) known: Option<DiskStamp>,
    pub(super) now: Option<DiskStamp>,
    pub(super) decodable: bool,
    pub(super) asked: bool,
}

pub(super) fn decide(f: Facts) -> Reaction {
    if f.saving {
        Reaction::Ignore
    } else if f.now == f.known {
        Reaction::Same
    } else if f.now.is_none() {
        Reaction::Ask(External::Deleted)
    } else if f.decodable && (f.asked || !f.dirty) {
        Reaction::Reload
    } else {
        Reaction::Ask(External::Changed)
    }
}

pub(super) fn trailing_fix(text: &Rope, policy: TrailingNewline) -> Option<(Range<usize>, String)> {
    let n = text.len_chars();
    match policy {
        TrailingNewline::Keep => None,
        TrailingNewline::Ensure => (n > 0 && text.char(n - 1) != '\n').then(|| (n..n, "\n".into())),
        TrailingNewline::Strip => {
            let k = (0..n).rev().take_while(|i| text.char(*i) == '\n').count();
            (k > 0).then(|| (n - k..n, String::new()))
        }
    }
}
impl EditorModel {
    pub fn saving(&self) -> bool {
        self.save_state.saving.is_some()
    }

    pub fn external(&self) -> External {
        self.disk_state.external
    }

    pub fn check_job(&self, generation: u64, reload: bool) -> CheckJob {
        CheckJob {
            generation,
            expect: self.disk_state.disk,
            reload,
            text: self.doc.text().clone(),
            version: self.doc.version(),
        }
    }

    pub fn checked(&mut self, c: Checked) -> CheckEnd {
        if self.loading.is_some() {
            return if c.reload {
                CheckEnd::Refused("the file is still loading".into())
            } else {
                CheckEnd::Done
            };
        }
        if !c.reload {
            if c.generation < self.disk_state.checked_at {
                return CheckEnd::Done;
            }
            self.disk_state.checked_at = c.generation;
        }
        let (now, text) = match c.disk {
            Disk::Gone => (None, None),
            Disk::Read(stamp, text) => (Some(stamp), text),
            Disk::Failed(why) => {
                if self.save_state.saving.is_some() {
                    return CheckEnd::Done;
                }
                self.disk_state.unreadable = true;
                self.disk_state.external = External::Changed;
                return if c.reload {
                    CheckEnd::Refused(why)
                } else {
                    CheckEnd::Done
                };
            }
        };
        self.disk_state.unreadable = false;
        if now.is_some() && now != self.disk_state.disk && text.is_none() {
            return CheckEnd::Done;
        }
        let (decoded, why) = match text {
            Some(Ok(fresh)) => (Some(fresh), None),
            Some(Err(e)) => (None, Some(e.to_string())),
            None => (None, None),
        };
        let facts = Facts {
            dirty: self.is_dirty(),
            saving: self.save_state.saving.is_some(),
            known: self.disk_state.disk,
            now,
            decodable: decoded.is_some(),
            asked: c.reload,
        };
        match decide(facts) {
            Reaction::Ignore => CheckEnd::Done,
            Reaction::Same => {
                self.disk_state.external = External::None;
                CheckEnd::Done
            }
            Reaction::Reload => match (now, decoded) {
                (Some(_), Some(_)) if c.version != self.doc.version() => {
                    CheckEnd::Again { reload: c.reload }
                }
                (Some(stamp), Some(fresh)) => {
                    self.take_disk(stamp, fresh.format, fresh.patch);
                    CheckEnd::Done
                }
                _ => CheckEnd::Done,
            },
            Reaction::Ask(e) => {
                self.disk_state.seen = now;
                self.disk_state.external = e;
                match why {
                    Some(why) if c.reload => CheckEnd::Refused(why),
                    _ => CheckEnd::Done,
                }
            }
        }
    }

    fn take_disk(&mut self, stamp: DiskStamp, d: Format, patch: Option<(Range<usize>, String)>) {
        let v0 = self.doc.version();
        let edits = self.doc.reload(patch);
        self.record(v0, edits);
        self.doc.seal();
        self.save_state.saved_step = self.doc.step_id();
        self.save_state.unsaved.clear();
        self.save_state.unsaved_lost = false;
        self.text_format.encoding = d.encoding;
        self.text_format.opened = d.encoding;
        self.text_format.eol = d.eol;
        self.text_format.disk_format = (d.encoding, d.eol);
        self.text_format.lossless = d.lossless;
        self.disk_state.disk = Some(stamp);
        self.disk_state.seen = Some(stamp);
        self.disk_state.external = External::None;
    }

    pub fn keep_mine(&mut self) {
        self.disk_state.disk = self.disk_state.seen;
        self.disk_state.force = self.disk_state.unreadable;
        self.disk_state.external = External::None;
    }

    pub fn save_job(&mut self, policy: TrailingNewline) -> Result<Option<SaveJob>, String> {
        if self.loading.is_some() {
            return Err("the file is still loading".into());
        }
        if self.read_only() {
            return Err("read-only: the file's bytes would not survive a save".into());
        }
        self.save_state.trailing = policy;
        self.doc.seal();
        if self.save_state.saving.is_some() {
            self.save_state.save_again = true;
            return Ok(None);
        }
        if let Some(fix) = trailing_fix(self.doc.text(), policy) {
            let v0 = self.doc.version();
            let edits = self.doc.replace_ranges(&[fix]);
            self.record(v0, edits);
        }
        let step = self.doc.step_id();
        self.save_state.saving = Some(step);
        self.save_state.save_version = Some(self.doc.version());
        Ok(Some(SaveJob {
            text: self.doc.text().clone(),
            encoding: self.text_format.encoding,
            eol: self.text_format.eol,
            step,
            expect: self.disk_state.disk,
            force: self.disk_state.force,
        }))
    }

    pub fn saved(&mut self, d: SaveDone) -> Result<Option<SaveJob>, SaveError> {
        if self.save_state.saving != Some(d.step) {
            return Ok(None);
        }
        self.save_state.saving = None;
        let again = std::mem::take(&mut self.save_state.save_again);
        let stamp = d.outcome?;
        if let Some(sv) = self.save_state.save_version.take() {
            self.save_state.unsaved.retain(|(v, _)| *v > sv);
            if self.doc.version() == sv {
                self.save_state.unsaved_lost = false;
            }
        }
        self.save_state.saved_step = d.step;
        self.text_format.disk_format = d.format;
        self.disk_state.disk = Some(stamp);
        self.disk_state.seen = Some(stamp);
        self.disk_state.force = false;
        self.disk_state.unreadable = false;
        self.disk_state.external = External::None;
        if again && self.is_dirty() {
            return Ok(self.save_job(self.save_state.trailing).ok().flatten());
        }
        Ok(None)
    }
}
