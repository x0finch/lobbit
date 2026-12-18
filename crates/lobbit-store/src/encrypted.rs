use std::{
    fs,
    io::{self, Write},
    marker::PhantomData,
    path::PathBuf,
};

use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305, XNonce,
};
use rand::RngCore;
use serde::{de::DeserializeOwned, Serialize};

pub type Key = [u8; 32];

const NONCE_LEN: usize = 24;

/// A fresh random storage key.
pub fn generate_key() -> Key {
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    key
}

/// A value stored as XChaCha20-Poly1305 encrypted JSON. Writes are atomic.
pub struct EncryptedJson<T> {
    path: PathBuf,
    cipher: XChaCha20Poly1305,
    _marker: PhantomData<fn() -> T>,
}

impl<T: Serialize + DeserializeOwned> EncryptedJson<T> {
    pub fn new(path: impl Into<PathBuf>, key: &Key) -> Self {
        Self {
            path: path.into(),
            cipher: XChaCha20Poly1305::new(key.into()),
            _marker: PhantomData,
        }
    }

    /// The stored value, or `None` if there is none or it cannot be decrypted (e.g. after the
    /// key was reset), in which case the caller starts fresh.
    pub fn load(&self) -> Option<T> {
        let bytes = fs::read(&self.path).ok()?;
        if bytes.len() < NONCE_LEN {
            return None;
        }
        let (nonce, sealed) = bytes.split_at(NONCE_LEN);
        let plain = self
            .cipher
            .decrypt(XNonce::from_slice(nonce), sealed)
            .ok()?;
        serde_json::from_slice(&plain).ok()
    }

    pub fn save(&self, value: &T) -> io::Result<()> {
        let plain = serde_json::to_vec(value).map_err(io::Error::other)?;
        let mut nonce = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce);
        let sealed = self
            .cipher
            .encrypt(XNonce::from_slice(&nonce), plain.as_slice())
            .map_err(|_| io::Error::other("encryption failed"))?;
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&nonce)?;
            f.write_all(&sealed)?;
            f.sync_all()?;
        }
        fs::rename(tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_wrong_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.bin");
        let key = generate_key();
        let store = EncryptedJson::<Vec<String>>::new(&path, &key);
        assert_eq!(store.load(), None);
        store.save(&vec!["secret".into()]).unwrap();
        assert_eq!(store.load(), Some(vec!["secret".to_string()]));
        let raw = fs::read(&path).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"secret"), "plaintext on disk");
        let other = EncryptedJson::<Vec<String>>::new(&path, &generate_key());
        assert_eq!(other.load(), None);
    }
}
