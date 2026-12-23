//! Carpetas favoritas de cada sitio. Van aparte de los sitios porque los comunes los comparten varias
//! personas, y las favoritas son de cada una.

use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

use crate::{error::Result, store};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folders {
    #[serde(default)]
    pub local: Vec<String>,
    #[serde(default)]
    pub remote: Vec<String>,
}

pub struct Favorites {
    path: PathBuf,
    by_site: Mutex<BTreeMap<String, Folders>>,
}

impl Favorites {
    pub fn open(path: PathBuf) -> Self {
        let by_site = store::load(&path).unwrap_or_default();
        Self { path, by_site: Mutex::new(by_site) }
    }

    pub fn get(&self, site: &str) -> Folders {
        self.by_site.lock().unwrap().get(site).cloned().unwrap_or_default()
    }

    pub fn set(&self, site: &str, folders: Folders) -> Result<()> {
        let mut all = self.by_site.lock().unwrap();
        let mut next = all.clone();
        if folders == Folders::default() {
            next.remove(site);
        } else {
            next.insert(site.to_owned(), folders);
        }
        if next != *all {
            store::save(&self.path, &next)?;
            *all = next;
        }
        Ok(())
    }
}
