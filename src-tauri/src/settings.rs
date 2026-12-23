//! Ajustes de las transferencias.

use std::{path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

use crate::{
    error::Result,
    limits::Limits,
    session::{DEFAULT_CONNECTIONS, MAX_CONNECTIONS},
    store,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Archivos que se copian a la vez en cada conexión.
    pub connections: usize,
    /// En KB por segundo. Cero es sin límite.
    pub upload_limit: u64,
    pub download_limit: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { connections: DEFAULT_CONNECTIONS, upload_limit: 0, download_limit: 0 }
    }
}

impl Settings {
    pub fn apply(&self, limits: &Limits) {
        limits.upload.set(self.upload_limit.saturating_mul(1024));
        limits.download.set(self.download_limit.saturating_mul(1024));
    }
}

pub struct SettingsStore {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl SettingsStore {
    pub fn open(path: PathBuf) -> Self {
        let current = store::load(&path).unwrap_or_default();
        Self { path, current: Mutex::new(current) }
    }

    pub fn get(&self) -> Settings {
        *self.current.lock().unwrap()
    }

    pub fn set(&self, mut settings: Settings) -> Result<Settings> {
        settings.connections = settings.connections.clamp(1, MAX_CONNECTIONS);
        store::save(&self.path, &settings)?;
        *self.current.lock().unwrap() = settings;
        Ok(settings)
    }
}
