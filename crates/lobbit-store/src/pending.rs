use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

use lobbit_core::{
    Content, Fingerprint, IncomingItem, ItemId, PendingStats, PendingStore, PendingView, Result,
};

struct Entry {
    id: ItemId,
    item: IncomingItem,
    at: SystemTime,
}

/// Content from untrusted peers. Texts are kept in memory only; files stay where the transport
/// staged them, inside [`FsPending::dir`], which is private to the app and cleared on start.
pub struct FsPending {
    dir: PathBuf,
    entries: Mutex<Vec<Entry>>,
    next: Mutex<u64>,
}

impl FsPending {
    /// Open the pending area, deleting anything left over from a previous run.
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        let dir = dir.into();
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            entries: Mutex::new(Vec::new()),
            next: Mutex::new(0),
        })
    }

    /// Where transports should stage incoming files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn delete_staged(&self, item: &IncomingItem) {
        if let Content::File(f) = &item.content {
            if f.path.starts_with(&self.dir) {
                let _ = fs::remove_file(&f.path);
            }
        }
    }
}

impl PendingStore for FsPending {
    fn hold(&self, item: IncomingItem) -> Result<ItemId> {
        let mut next = self.next.lock().unwrap();
        *next += 1;
        let id = ItemId(*next);
        self.entries.lock().unwrap().push(Entry {
            id,
            item,
            at: SystemTime::now(),
        });
        Ok(id)
    }

    fn release(&self, id: ItemId) -> Option<IncomingItem> {
        let mut entries = self.entries.lock().unwrap();
        let at = entries.iter().position(|e| e.id == id)?;
        Some(entries.remove(at).item)
    }

    fn discard(&self, id: ItemId) -> bool {
        match self.release(id) {
            Some(item) => {
                self.delete_staged(&item);
                true
            }
            None => false,
        }
    }

    fn discard_from(&self, sender: &Fingerprint) {
        let mut entries = self.entries.lock().unwrap();
        let (gone, kept): (Vec<_>, Vec<_>) =
            entries.drain(..).partition(|e| e.item.sender == *sender);
        *entries = kept;
        drop(entries);
        for e in gone {
            self.delete_staged(&e.item);
        }
    }

    fn stats(&self, sender: &Fingerprint) -> PendingStats {
        let entries = self.entries.lock().unwrap();
        PendingStats {
            from_sender: entries.iter().filter(|e| e.item.sender == *sender).count(),
            total: entries.len(),
        }
    }

    fn expire(&self, cutoff: SystemTime) -> usize {
        let mut entries = self.entries.lock().unwrap();
        let (gone, kept): (Vec<_>, Vec<_>) = entries.drain(..).partition(|e| e.at < cutoff);
        *entries = kept;
        drop(entries);
        let n = gone.len();
        for e in gone {
            self.delete_staged(&e.item);
        }
        n
    }

    fn list(&self) -> Vec<PendingView> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .rev()
            .map(|e| PendingView {
                id: e.id,
                item: e.item.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lobbit_core::{FileContent, Origin};

    #[test]
    fn discard_deletes_the_staged_file() {
        let root = tempfile::tempdir().unwrap();
        let pending = FsPending::open(root.path().join("pending")).unwrap();
        let staged = pending.dir().join("a.txt");
        fs::write(&staged, b"x").unwrap();
        let id = pending
            .hold(IncomingItem {
                sender: Fingerprint([1; 32]),
                content: Content::File(FileContent {
                    name: "a.txt".into(),
                    size: 1,
                    path: staged.clone(),
                }),
                origin: Origin::Manual,
            })
            .unwrap();
        assert!(pending.discard(id));
        assert!(!staged.exists());
    }

    #[test]
    fn expire_removes_old_items() {
        let root = tempfile::tempdir().unwrap();
        let pending = FsPending::open(root.path().join("pending")).unwrap();
        pending
            .hold(IncomingItem {
                sender: Fingerprint([1; 32]),
                content: Content::Text("t".into()),
                origin: Origin::Manual,
            })
            .unwrap();
        assert_eq!(pending.expire(SystemTime::UNIX_EPOCH), 0);
        assert_eq!(
            pending.expire(SystemTime::now() + std::time::Duration::from_secs(1)),
            1
        );
    }
}
