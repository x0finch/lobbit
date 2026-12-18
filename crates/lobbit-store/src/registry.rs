use std::{collections::HashMap, path::Path, sync::Mutex};

use lobbit_core::{Fingerprint, PeerRecord, PeerRegistry, Result};

use crate::encrypted::{EncryptedJson, Key};

/// Known peers and their trust levels, in an encrypted file.
pub struct FileRegistry {
    file: EncryptedJson<Vec<PeerRecord>>,
    records: Mutex<HashMap<Fingerprint, PeerRecord>>,
}

impl FileRegistry {
    pub fn open(path: impl AsRef<Path>, key: &Key) -> Self {
        let file: EncryptedJson<Vec<PeerRecord>> = EncryptedJson::new(path.as_ref(), key);
        let records = file
            .load()
            .unwrap_or_default()
            .into_iter()
            .map(|r: PeerRecord| (r.fingerprint, r))
            .collect();
        Self {
            file,
            records: Mutex::new(records),
        }
    }
}

impl PeerRegistry for FileRegistry {
    fn get(&self, fingerprint: &Fingerprint) -> Option<PeerRecord> {
        self.records.lock().unwrap().get(fingerprint).cloned()
    }

    fn put(&self, record: PeerRecord) -> Result<()> {
        let mut records = self.records.lock().unwrap();
        records.insert(record.fingerprint, record);
        let all: Vec<_> = records.values().cloned().collect();
        self.file.save(&all)?;
        Ok(())
    }

    fn all(&self) -> Vec<PeerRecord> {
        let mut all: Vec<_> = self.records.lock().unwrap().values().cloned().collect();
        all.sort_by(|a, b| {
            a.alias
                .cmp(&b.alias)
                .then(a.fingerprint.cmp(&b.fingerprint))
        });
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lobbit_core::{PeerKind, Trust};

    #[test]
    fn survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers.bin");
        let key = crate::generate_key();
        let fp = Fingerprint([7; 32]);
        {
            let reg = FileRegistry::open(&path, &key);
            let mut r = PeerRecord::new(fp, "Mac mini", PeerKind::Native);
            r.trust = Trust::Trusted;
            reg.put(r).unwrap();
        }
        let reg = FileRegistry::open(&path, &key);
        assert_eq!(reg.get(&fp).unwrap().trust, Trust::Trusted);
    }
}
