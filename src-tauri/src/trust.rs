//! Certificados y claves de servidor que el usuario ha aceptado.

use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

use crate::{error::Result, store};

pub struct TrustStore {
    path: PathBuf,
    known: Mutex<BTreeMap<String, String>>,
}

impl TrustStore {
    pub fn open(path: PathBuf) -> Self {
        let known = store::load(&path).unwrap_or_default();
        Self { path, known: Mutex::new(known) }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.known.lock().unwrap().get(key).cloned()
    }

    pub fn accept(&self, key: &str, fingerprint: &str) -> Result<()> {
        let mut known = self.known.lock().unwrap();
        known.insert(key.to_owned(), fingerprint.to_owned());
        store::save(&self.path, &*known)
    }
}
