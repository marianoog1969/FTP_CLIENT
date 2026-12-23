//! Certificados y claves de servidor que el usuario ha aceptado.

use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

use crate::error::{local_error, Result};

pub struct TrustStore {
    path: PathBuf,
    known: Mutex<BTreeMap<String, String>>,
}

impl TrustStore {
    pub fn open(path: PathBuf) -> Self {
        let known = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { path, known: Mutex::new(known) }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.known.lock().unwrap().get(key).cloned()
    }

    pub fn accept(&self, key: &str, fingerprint: &str) -> Result<()> {
        let mut known = self.known.lock().unwrap();
        known.insert(key.to_owned(), fingerprint.to_owned());
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| local_error(dir, e))?;
        }
        let json = serde_json::to_vec_pretty(&*known).expect("un mapa de textos siempre se serializa");
        let temp = self.path.with_extension("tmp");
        std::fs::write(&temp, json).map_err(|e| local_error(&temp, e))?;
        std::fs::rename(&temp, &self.path).map_err(|e| local_error(&self.path, e))
    }
}
