//! Gestor de sitios. Los datos van a un JSON y las contraseñas, aparte, al almacén de Windows.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::{ConnectParams, Protocol},
    error::{local_error, AppError, Result},
    filezilla, secrets, store,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    /// Vacío en un sitio nuevo; lo asigna `save`.
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_file: Option<String>,
    /// Carpetas que se abren al conectar.
    pub remote_dir: Option<String>,
    pub local_dir: Option<String>,
    /// Hay una contraseña guardada en Windows.
    #[serde(default)]
    pub has_password: bool,
}

impl Site {
    fn connection(&self, password: String) -> ConnectParams {
        ConnectParams {
            protocol: self.protocol,
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            password,
            key_file: self.key_file.clone(),
        }
    }
}

/// Sitio que llega de otro programa o de otro equipo.
pub struct Incoming {
    pub site: Site,
    pub password: Option<String>,
}

/// Resultado de importar.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub added: usize,
    /// Ya estaban.
    pub repeated: usize,
    /// Nombres de los que se han añadido sin contraseña ni clave.
    pub without_password: Vec<String>,
    /// Nombres de los que usan algo que este programa no tiene.
    pub unknown: Vec<String>,
}

/// Archivo con el que se llevan los sitios a otro equipo. No lleva contraseñas.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Export {
    cliente_ftp: u32,
    sites: Vec<Site>,
}

pub struct Sites {
    path: PathBuf,
    all: Mutex<Vec<Site>>,
}

impl Sites {
    pub fn open(path: PathBuf) -> Self {
        // Si el archivo no se entiende se aparta en lugar de sobrescribirlo.
        let all = store::load(&path);
        if all.is_none() && path.exists() {
            let _ = std::fs::rename(&path, path.with_extension("ilegible.json"));
        }
        Self { path, all: Mutex::new(all.unwrap_or_default()) }
    }

    pub fn list(&self) -> Vec<Site> {
        self.all.lock().unwrap().clone()
    }

    /// `password`: `None` conserva la guardada y un texto vacío la borra.
    pub fn save(&self, mut site: Site, password: Option<String>) -> Result<Site> {
        site.name = site.name.trim().to_owned();
        if site.name.is_empty() || site.host.is_empty() {
            return Err(AppError::other("Escribe al menos el nombre y el servidor."));
        }
        let mut all = self.all.lock().unwrap();
        if site.id.is_empty() {
            site.id = new_id();
        }
        let position = all.iter().position(|s| s.id == site.id);
        site.has_password = match password.as_deref() {
            None => position.is_some_and(|i| all[i].has_password),
            Some("") => {
                secrets::delete(&site.id)?;
                false
            }
            Some(password) => {
                secrets::write(&site.id, &site.user, password)?;
                true
            }
        };
        let mut next = all.clone();
        match position {
            Some(i) => next[i] = site.clone(),
            None => next.push(site.clone()),
        }
        next.sort_by_key(|s| s.name.to_lowercase());
        store::save(&self.path, &next)?;
        *all = next;
        Ok(site)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let mut all = self.all.lock().unwrap();
        let next: Vec<Site> = all.iter().filter(|s| s.id != id).cloned().collect();
        store::save(&self.path, &next)?;
        *all = next;
        secrets::delete(id)
    }

    /// Escribe todos los sitios en `path`. Devuelve cuántos.
    pub fn export(&self, path: &Path) -> Result<usize> {
        let mut sites = self.list();
        for site in &mut sites {
            site.id.clear();
            site.has_password = false;
        }
        let count = sites.len();
        store::save(path, &Export { cliente_ftp: 1, sites })?;
        Ok(count)
    }

    /// Añade los sitios de un archivo de FileZilla o de uno escrito por `export`.
    pub fn import(&self, path: &Path) -> Result<Imported> {
        let bytes = std::fs::read(path).map_err(|e| local_error(path, e))?;
        let text = String::from_utf8_lossy(&bytes);
        let (incoming, unknown) = if text.trim_start_matches('\u{feff}').trim_start().starts_with('<') {
            filezilla::parse(&text)?
        } else {
            let export: Export = serde_json::from_str(&text)
                .map_err(|_| AppError::other("Ese archivo no es una lista de sitios."))?;
            let sites = export.sites.into_iter();
            (sites.map(|site| Incoming { site, password: None }).collect(), Vec::new())
        };
        let mut result = Imported { unknown, ..Default::default() };
        for Incoming { mut site, password } in incoming {
            site.id.clear();
            let same = |s: &Site| {
                (&s.name, s.protocol, &s.host, s.port, &s.user)
                    == (&site.name, site.protocol, &site.host, site.port, &site.user)
            };
            if self.list().iter().any(same) {
                result.repeated += 1;
                continue;
            }
            let bare = password.is_none() && site.key_file.is_none();
            // Si Windows no guarda la contraseña, el sitio se añade igual y la pedirá.
            let (saved, bare) = match self.save(site.clone(), password.clone()) {
                Err(_) if password.is_some() => (self.save(site, None)?, true),
                saved => (saved?, bare),
            };
            if bare {
                result.without_password.push(saved.name);
            }
            result.added += 1;
        }
        Ok(result)
    }

    /// Datos para conectar con una cuenta, si hay un sitio que la tenga con su contraseña.
    pub fn account(&self, server_key: &str) -> Option<ConnectParams> {
        let same = |s: &Site| s.connection(String::new()).server_key() == server_key;
        self.list().into_iter().filter(same).find_map(|site| self.params(&site.id, None).ok().flatten())
    }

    /// Datos para conectar. `None` si el sitio no tiene contraseña guardada y no se ha escrito.
    pub fn params(&self, id: &str, typed: Option<String>) -> Result<Option<ConnectParams>> {
        let site = self.list().into_iter().find(|s| s.id == id);
        let site = site.ok_or_else(|| AppError::other("Ese sitio ya no existe."))?;
        let password = match typed {
            Some(password) => password,
            None => match secrets::read(id)? {
                Some(password) => password,
                // Una clave privada puede no llevar frase de paso.
                None if site.key_file.is_some() => String::new(),
                None => return Ok(None),
            },
        };
        Ok(Some(site.connection(password)))
    }
}

fn new_id() -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{:x}-{count:x}", now.as_micros())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_passwords_out_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sitios.json");
        let sites = Sites::open(path.clone());
        let site = Site {
            id: String::new(),
            name: " Web ".into(),
            protocol: Protocol::Sftp,
            host: "ejemplo.es".into(),
            port: 22,
            user: "ana".into(),
            key_file: None,
            remote_dir: Some("/www".into()),
            local_dir: None,
            has_password: false,
        };
        let saved = sites.save(site, Some("secreta".into())).unwrap();
        assert_eq!((saved.name.as_str(), saved.has_password), ("Web", true));
        assert!(!std::fs::read_to_string(&path).unwrap().contains("secreta"));

        // Editar sin tocar la contraseña la conserva, también al volver a abrir.
        sites.save(Site { port: 2222, ..saved.clone() }, None).unwrap();
        let sites = Sites::open(path);
        let params = sites.params(&saved.id, None).unwrap().unwrap();
        assert_eq!((params.port, params.password.as_str()), (2222, "secreta"));

        sites.save(saved.clone(), Some(String::new())).unwrap();
        assert!(sites.params(&saved.id, None).unwrap().is_none());
        assert_eq!(sites.params(&saved.id, Some("a mano".into())).unwrap().unwrap().password, "a mano");
        sites.delete(&saved.id).unwrap();
        assert!(sites.list().is_empty());
    }

    #[test]
    fn exports_without_passwords_and_imports_once() {
        let dir = tempfile::tempdir().unwrap();
        let sites = Sites::open(dir.path().join("sitios.json"));
        let site = Site {
            id: String::new(),
            name: "Web".into(),
            protocol: Protocol::Ftps,
            host: "ejemplo.es".into(),
            port: 21,
            user: "ana".into(),
            key_file: None,
            remote_dir: Some("/www".into()),
            local_dir: None,
            has_password: false,
        };
        sites.save(site, Some("secreta".into())).unwrap();
        let file = dir.path().join("exportado.json");
        assert_eq!(sites.export(&file).unwrap(), 1);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("secreta"));
        assert_eq!(sites.import(&file).unwrap(), Imported { repeated: 1, ..Default::default() });

        let other = Sites::open(dir.path().join("otro.json"));
        let expected = Imported { added: 1, without_password: vec!["Web".into()], ..Default::default() };
        assert_eq!(other.import(&file).unwrap(), expected);
        assert_eq!(other.list()[0].remote_dir.as_deref(), Some("/www"));
        assert!(!other.list()[0].has_password);
    }
}
