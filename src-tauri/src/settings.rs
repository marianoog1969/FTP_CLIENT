//! Ajustes que necesita el motor. Los que solo cambian el aspecto los guarda la interfaz.

use std::{path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

use crate::{
    engine::proxy::{Proxy, ProxyKind},
    error::{AppError, Result},
    limits::Limits,
    secrets,
    session::{DEFAULT_CONNECTIONS, MAX_CONNECTIONS},
    store,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Archivos que se copian a la vez en cada conexión.
    pub connections: usize,
    /// En KB por segundo. Cero es sin límite.
    pub upload_limit: u64,
    pub download_limit: u64,
    /// Avisa con un mensaje de Windows cuando acaba una transferencia larga.
    pub notify_finished: bool,
    /// Hace las sincronizaciones programadas también con el programa cerrado.
    pub background: bool,
    /// Carpeta, normalmente de red, con la lista de sitios común.
    pub shared_dir: Option<PathBuf>,
    pub proxy: Option<ProxySettings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettings {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub user: String,
    /// Hay una contraseña guardada en Windows.
    #[serde(default)]
    pub has_password: bool,
}

/// Nombre de la contraseña del proxy en el almacén de Windows.
const PROXY_SECRET: &str = "proxy";

impl Default for Settings {
    fn default() -> Self {
        Self {
            connections: DEFAULT_CONNECTIONS,
            upload_limit: 0,
            download_limit: 0,
            notify_finished: true,
            background: true,
            shared_dir: None,
            proxy: None,
        }
    }
}

impl Settings {
    pub fn apply(&self, limits: &Limits) {
        limits.upload.set(self.upload_limit.saturating_mul(1024));
        limits.download.set(self.download_limit.saturating_mul(1024));
    }

    /// Proxy con el que conectar, con su contraseña.
    pub fn proxy(&self) -> Result<Option<Proxy>> {
        let Some(ProxySettings { kind, host, port, user, has_password }) = self.proxy.clone() else {
            return Ok(None);
        };
        let password = if has_password { secrets::read(PROXY_SECRET)?.unwrap_or_default() } else { String::new() };
        Ok(Some(Proxy { kind, host, port, user, password }))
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
        self.current.lock().unwrap().clone()
    }

    /// `proxy_password`: `None` conserva la guardada y un texto vacío la borra.
    pub fn set(&self, mut settings: Settings, proxy_password: Option<String>) -> Result<Settings> {
        settings.connections = settings.connections.clamp(1, MAX_CONNECTIONS);
        let mut current = self.current.lock().unwrap();
        match &mut settings.proxy {
            Some(proxy) => {
                proxy.host = proxy.host.trim().to_owned();
                if proxy.host.is_empty() || proxy.port == 0 {
                    return Err(AppError::other("Escribe el servidor y el puerto del proxy."));
                }
                proxy.has_password = match proxy_password.as_deref() {
                    None => current.proxy.as_ref().is_some_and(|p| p.has_password),
                    Some("") => {
                        secrets::delete(PROXY_SECRET)?;
                        false
                    }
                    Some(password) => {
                        secrets::write(PROXY_SECRET, &proxy.user, password)?;
                        true
                    }
                };
            }
            None if current.proxy.is_some() => secrets::delete(PROXY_SECRET)?,
            None => {}
        }
        store::save(&self.path, &settings)?;
        *current = settings.clone();
        Ok(settings)
    }
}
