use std::{path::Path, sync::Mutex, time::SystemTime};

use lobbit_core::{Fingerprint, Outbox, QueuedItem, Result};

use crate::encrypted::{EncryptedJson, Key};

/// Items waiting for offline peers. Files are stored by path; texts are stored encrypted.
pub struct FileOutbox {
    file: EncryptedJson<Vec<QueuedItem>>,
    items: Mutex<Vec<QueuedItem>>,
}

impl FileOutbox {
    pub fn open(path: impl AsRef<Path>, key: &Key) -> Self {
        let file = EncryptedJson::new(path.as_ref(), key);
        let items = file.load().unwrap_or_default();
        Self {
            file,
            items: Mutex::new(items),
        }
    }

    fn save(&self, items: &[QueuedItem]) {
        // A failed save only loses the queue on restart; the items are still sent this session.
        let _ = self.file.save(&items.to_vec());
    }
}

impl Outbox for FileOutbox {
    fn push(&self, item: QueuedItem) -> Result<()> {
        let mut items = self.items.lock().unwrap();
        items.push(item);
        self.file.save(&items.clone())?;
        Ok(())
    }

    fn take_for(&self, to: &Fingerprint) -> Vec<QueuedItem> {
        let mut items = self.items.lock().unwrap();
        let (taken, kept): (Vec<_>, Vec<_>) = items.drain(..).partition(|i| i.to == *to);
        *items = kept;
        self.save(&items);
        taken
    }

    fn list(&self) -> Vec<QueuedItem> {
        self.items.lock().unwrap().clone()
    }

    fn expire(&self, cutoff: SystemTime) -> Vec<QueuedItem> {
        let mut items = self.items.lock().unwrap();
        let (old, kept): (Vec<_>, Vec<_>) = items.drain(..).partition(|i| i.queued_at < cutoff);
        *items = kept;
        self.save(&items);
        old
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lobbit_core::Content;

    #[test]
    fn queue_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let key = crate::generate_key();
        let path = dir.path().join("outbox.bin");
        let to = Fingerprint([3; 32]);
        FileOutbox::open(&path, &key)
            .push(QueuedItem {
                to,
                content: Content::Text("later".into()),
                queued_at: SystemTime::now(),
            })
            .unwrap();
        let outbox = FileOutbox::open(&path, &key);
        assert_eq!(outbox.take_for(&to).len(), 1);
        assert!(FileOutbox::open(&path, &key).list().is_empty());
    }
}
