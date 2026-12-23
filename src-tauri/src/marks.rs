//! Archivos que quedaron a medias. Con esto se reanudan aunque se haya cerrado la aplicación.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::{engine::Stat, store};

/// Lo que se estaba copiando. Si el original cambia, lo que hay en el destino ya no sirve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    source: String,
    size: u64,
    modified: i64,
}

impl Mark {
    /// Sin fecha no se puede saber si el original ha cambiado, y no se reanuda.
    pub fn new(source: &str, stat: Stat) -> Option<Self> {
        Some(Self { source: source.to_owned(), size: stat.size, modified: stat.modified? })
    }
}

pub struct Marks {
    path: PathBuf,
    by_target: Mutex<BTreeMap<String, Mark>>,
}

impl Marks {
    pub fn open(path: PathBuf) -> Self {
        let by_target = store::load(&path).unwrap_or_default();
        Self { path, by_target: Mutex::new(by_target) }
    }

    pub fn matches(&self, target: &str, mark: &Mark) -> bool {
        self.by_target.lock().unwrap().get(target) == Some(mark)
    }

    pub fn set(&self, target: &str, mark: Mark) {
        let mut all = self.by_target.lock().unwrap();
        if all.get(target) != Some(&mark) {
            all.insert(target.to_owned(), mark);
            self.save(&all);
        }
    }

    pub fn forget(&self, target: &str) {
        let mut all = self.by_target.lock().unwrap();
        if all.remove(target).is_some() {
            self.save(&all);
        }
    }

    /// Si no se puede guardar solo se pierde la opción de reanudar tras cerrar la aplicación.
    fn save(&self, all: &BTreeMap<String, Mark>) {
        let _ = store::save(&self.path, all);
    }
}

pub fn local_stat(path: &Path) -> Option<Stat> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stat { size: meta.len(), modified: crate::local::modified(&meta) })
}
