//! A file in the settings folder that the app keeps in memory while it runs (the stars, tags, notes, lost clips and share links). The copy here is the one that counts: every change is made to it, once, by whichever thread has one, and the file is only ever written from it, whole.
//! So a file that's held costs nothing but a later save, and one that was never read is never written.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Serialize, de::DeserializeOwned};

use crate::clips::{Unread, read_tries, save_unlocked};

pub(crate) struct Kept<T> {
    pub(crate) file: PathBuf,
    read: fn(&Path) -> Result<T, Unread>,
    now: Mutex<Now<T>>,
    /// Held while the file is read in or saved. Never by a change, so the window can always make one.
    disk: Mutex<()>,
}

struct Now<T> {
    /// None until the file could be read.
    value: Option<T>,
    /// The file doesn't have all of `value` yet.
    unsaved: bool,
}

impl<T: Clone + PartialEq + Default + Serialize + DeserializeOwned> Kept<T> {
    /// The store in `file`, not read yet; `read` reads it.
    pub(crate) fn new(file: PathBuf, read: fn(&Path) -> Result<T, Unread>) -> Self {
        Kept { file, read, now: Mutex::new(Now { value: None, unsaved: false }), disk: Mutex::new(()) }
    }

    /// What it holds now; None while it was never read.
    pub(crate) fn get(&self) -> Option<T> {
        self.now.lock().unwrap().value.clone()
    }

    /// `get`, reading the file if that's still to be done. A held file is waited for, so not for the
    /// window while it's open.
    pub(crate) fn load(&self) -> Result<T, Unread> {
        if let Some(value) = self.get() {
            return Ok(value);
        }
        let _disk = self.disk.lock();
        if let Some(value) = self.get() {
            return Ok(value);
        }
        let (late, damaged) = self.late()?;
        let unsaved = late.is_some();
        let value = late.map_or_else(|| (self.read)(&self.file), Ok)?;
        if damaged {
            crate::clips::newest_missing(&self.file);
        }
        *self.now.lock().unwrap() = Now { value: Some(value.clone()), unsaved };
        Ok(value)
    }

    /// Makes `change`, in memory only: `save` is next. None, with nothing changed, while it was never read.
    pub(crate) fn change<R>(&self, change: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut now = self.now.lock().unwrap();
        let value = now.value.as_mut()?;
        let before = value.clone();
        let out = change(value);
        let changed = *value != before;
        now.unsaved |= changed;
        Some(out)
    }

    pub(crate) fn unsaved(&self) -> bool {
        self.now.lock().unwrap().unsaved
    }

    /// Has the next `save` write the file even if nothing changes: it may be missing or damaged.
    pub(crate) fn save_again(&self) {
        let mut now = self.now.lock().unwrap();
        now.unsaved = now.value.is_some();
    }

    /// Writes what isn't in the file yet, `quick` as for `clips::write_by`. False if it couldn't be:
    /// it stays `unsaved`. Always what's here at that moment, so a slow thread never saves an older copy.
    pub(crate) fn save(&self, quick: bool) -> bool {
        let _disk = self.disk.lock();
        let value = {
            let mut now = self.now.lock().unwrap();
            if !std::mem::take(&mut now.unsaved) {
                return true;
            }
            now.value.clone().unwrap_or_default()
        };
        let saved = save_unlocked(&self.file, &value, quick);
        if saved {
            self.drop_late();
        } else {
            self.now.lock().unwrap().unsaved = true;
        }
        saved
    }

    /// The last `save`, as the app closes. A held file isn't waited for, as Windows may not wait either:
    /// it goes in one beside it, which the next start reads instead (`late`). False if neither worked.
    pub(crate) fn close(&self) -> bool {
        if self.save(true) {
            return true;
        }
        let late = self.late_file();
        let Some(value) = self.get() else { return true };
        // One that wasn't used (`late`) mustn't become this one's backup.
        if written(&late) != written(&self.file) {
            self.drop_late();
        }
        if !save_unlocked(&late, &value, false) {
            return false;
        }
        // By this the next start knows the file is still the one it stands in for, whatever the clock does.
        if let Some(at) = written(&self.file)
            && let Err(e) = set_written(&late, at)
        {
            crate::log::write(&format!("Couldn't mark {} as the newer one: {e}", late.display()));
        }
        crate::log::write(&format!("It's kept in {} until the next start.", late.display()));
        true
    }

    fn drop_late(&self) {
        let late = self.late_file();
        let _ = std::fs::remove_file(late.with_extension("json.bak"));
        let _ = std::fs::remove_file(late);
    }

    fn late_file(&self) -> PathBuf {
        self.file.with_extension("late.json")
    }

    /// What `close` couldn't put in the file, unless the file was written since, and whether it was
    /// damaged: then it's what an earlier close kept, or nothing, and the newest changes are missing.
    fn late(&self) -> Result<(Option<T>, bool), Unread> {
        let late = self.late_file();
        let Some(at) = written(&late) else { return Ok((None, false)) };
        if written(&self.file).is_some_and(|file| file != at) {
            crate::log::write(&format!("{} was written after {} was kept beside it, so that one isn't used.", self.file.display(), late.display()));
            return Ok((None, false));
        }
        crate::log::write(&format!("{} was held when the app last closed, so what was kept beside it is used.", self.file.display()));
        match read_tries(&late, 6) {
            Err(e) if e.is_damaged() => {
                crate::log::write(&format!("{e}. The file it stood in for is used."));
                Ok((None, true))
            }
            read => read.map(|value| (Some(value), crate::clips::was_backup(&late))),
        }
    }

    /// As if read from its file.
    #[cfg(test)]
    pub(crate) fn made_up(&self, value: T) {
        *self.now.lock().unwrap() = Now { value: Some(value), unsaved: false };
    }
}

/// When `file` was last written; None if it isn't there.
fn written(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// Sets when `file` was last written, also while another program holds it: only its attributes are
/// opened, which no program can keep to itself.
pub(crate) fn set_written(file: &Path, at: SystemTime) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let attributes = windows::Win32::Storage::FileSystem::FILE_WRITE_ATTRIBUTES.0;
    std::fs::OpenOptions::new().access_mode(attributes).open(file)?.set_modified(at)
}
