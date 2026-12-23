//! Gestor de sitios. Los datos van a un JSON y las contraseñas, aparte, al almacén de Windows.

use std::{path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

use crate::{
    engine::{ConnectParams, Protocol},
    error::{AppError, Result},
    secrets, store,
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
        Ok(Some(ConnectParams {
            protocol: site.protocol,
            host: site.host,
            port: site.port,
            user: site.user,
            password,
            key_file: site.key_file,
        }))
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
}
