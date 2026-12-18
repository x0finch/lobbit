use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use lobbit_core::{History, HistoryEntry, HistoryKind, Result};

use crate::encrypted::{EncryptedJson, Key};

/// Entries kept per kind.
const KEEP_PER_KIND: usize = 50;
/// Text entries older than this are dropped.
const TEXT_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// File area and clipboard history, in an encrypted file. Files are kept by path only.
pub struct FileHistory {
    file: EncryptedJson<Vec<HistoryEntry>>,
    entries: Mutex<Vec<HistoryEntry>>,
}

impl FileHistory {
    pub fn open(path: impl AsRef<Path>, key: &Key) -> Self {
        let file = EncryptedJson::new(path.as_ref(), key);
        let mut entries = file.load().unwrap_or_default();
        prune(&mut entries, SystemTime::now());
        Self {
            file,
            entries: Mutex::new(entries),
        }
    }

    fn save(&self, entries: &[HistoryEntry]) -> Result<()> {
        self.file.save(&entries.to_vec())?;
        Ok(())
    }
}

/// Keep the newest entries of each kind, and texts younger than a week. Oldest first.
fn prune(entries: &mut Vec<HistoryEntry>, now: SystemTime) {
    let cutoff = now
        .checked_sub(TEXT_MAX_AGE)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let (mut files, mut texts) = (0, 0);
    let mut kept: Vec<HistoryEntry> = entries
        .drain(..)
        .rev()
        .filter(|e| match e.kind {
            HistoryKind::File { .. } => {
                files += 1;
                files <= KEEP_PER_KIND
            }
            HistoryKind::Text(_) => {
                texts += 1;
                texts <= KEEP_PER_KIND && e.at >= cutoff
            }
        })
        .collect();
    kept.reverse();
    *entries = kept;
}

impl History for FileHistory {
    fn record(&self, entry: HistoryEntry) -> Result<()> {
        let mut entries = self.entries.lock().unwrap();
        entries.push(entry);
        prune(&mut entries, SystemTime::now());
        self.save(&entries)
    }

    fn recent(&self, limit: usize) -> Vec<HistoryEntry> {
        let mut entries = self.entries.lock().unwrap();
        prune(&mut entries, SystemTime::now());
        entries.iter().rev().take(limit).cloned().collect()
    }

    fn clear_texts(&self) -> Result<()> {
        let mut entries = self.entries.lock().unwrap();
        entries.retain(|e| !matches!(e.kind, HistoryKind::Text(_)));
        self.save(&entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lobbit_core::{Direction, Fingerprint};

    fn text(s: &str, at: SystemTime) -> HistoryEntry {
        HistoryEntry {
            direction: Direction::Incoming,
            peer: Fingerprint([1; 32]),
            kind: HistoryKind::Text(s.into()),
            at,
        }
    }

    #[test]
    fn keeps_fifty_and_a_week() {
        let now = SystemTime::now();
        let mut entries: Vec<_> = (0..60).map(|i| text(&i.to_string(), now)).collect();
        entries.insert(0, text("old", now - Duration::from_secs(8 * 24 * 3600)));
        prune(&mut entries, now);
        assert_eq!(entries.len(), 50);
        assert!(matches!(&entries[49].kind, HistoryKind::Text(t) if t == "59"));
    }

    #[test]
    fn clear_texts_persists() {
        let dir = tempfile::tempdir().unwrap();
        let key = crate::generate_key();
        let path = dir.path().join("history.bin");
        let h = FileHistory::open(&path, &key);
        h.record(text("a", SystemTime::now())).unwrap();
        h.clear_texts().unwrap();
        assert!(FileHistory::open(&path, &key).recent(10).is_empty());
    }
}
