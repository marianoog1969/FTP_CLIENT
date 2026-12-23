//! Pequeños archivos JSON en la carpeta de datos de la aplicación.

use std::path::Path;

use serde::{de::DeserializeOwned, Serialize};

use crate::error::{local_error, AppError, Result};

/// `None` si el archivo no existe todavía o no se entiende.
pub fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Escribe aparte y sustituye, para no dejar nunca el archivo a medias.
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| local_error(dir, e))?;
    }
    let json = serde_json::to_vec_pretty(value).map_err(|e| AppError::other(e.to_string()))?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, json).map_err(|e| local_error(&temp, e))?;
    std::fs::rename(&temp, path).map_err(|e| local_error(path, e))
}
