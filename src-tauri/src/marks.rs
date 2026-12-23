//! Archivos que quedaron a medias. Con esto se reanudan aunque se haya cerrado la aplicación. La lista la
//! comparten la ventana y las sincronizaciones hechas con ella cerrada: se relee antes de usarla.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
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
    seen: Mutex<Seen>,
}

struct Seen {
    by_target: BTreeMap<String, Mark>,
    read: Instant,
}

/// Al comparar carpetas se consulta por cada archivo: no se relee todas las veces.
const FRESH: Duration = Duration::from_secs(1);

impl Marks {
    pub fn open(path: PathBuf) -> Self {
        let by_target = store::load(&path).unwrap_or_default();
        Self { path, seen: Mutex::new(Seen { by_target, read: Instant::now() }) }
    }

    pub fn matches(&self, target: &str, mark: &Mark) -> bool {
        let mut seen = self.seen.lock().unwrap();
        if seen.read.elapsed() > FRESH {
            let _lock = store::lock(&self.path);
            self.read(&mut seen);
        }
        seen.by_target.get(target) == Some(mark)
    }

    pub fn set(&self, target: &str, mark: Mark) {
        self.change(|all| all.insert(target.to_owned(), mark.clone()).as_ref() != Some(&mark));
    }

    pub fn forget(&self, target: &str) {
        self.change(|all| all.remove(target).is_some());
    }

    fn read(&self, seen: &mut Seen) {
        seen.by_target = store::load(&self.path).unwrap_or_default();
        seen.read = Instant::now();
    }

    /// `change` devuelve si ha cambiado algo. Si no se puede guardar solo se pierde la opción de reanudar.
    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, Mark>) -> bool) {
        let mut seen = self.seen.lock().unwrap();
        let _lock = store::lock(&self.path);
        self.read(&mut seen);
        if change(&mut seen.by_target) {
            let _ = store::save(&self.path, &seen.by_target);
        }
    }
}

pub fn local_stat(path: &Path) -> Option<Stat> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stat { size: meta.len(), modified: crate::local::modified(&meta) })
}
