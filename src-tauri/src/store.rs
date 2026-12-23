//! Pequeños archivos JSON en la carpeta de datos de la aplicación.

use std::{fs::File, path::Path};

use serde::{de::DeserializeOwned, Serialize};

use crate::error::{local_error, AppError, Result};

/// Reserva `path` frente a otras copias del programa mientras se conserve lo que devuelve. Hace falta para
/// los archivos que cambian a la vez la ventana y las sincronizaciones hechas con ella cerrada.
pub fn lock(path: &Path) -> Option<File> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = File::options().create(true).truncate(false).write(true).open(path.with_extension("lock")).ok()?;
    file.lock().ok()?;
    Some(file)
}

/// `None` si el archivo no existe todavía o no se entiende.
pub fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Escribe aparte y sustituye, para no dejar nunca el archivo a medias.
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let json = serde_json::to_vec_pretty(value).map_err(|e| AppError::other(e.to_string()))?;
    write(path, json)
}

/// Sin espacios, para lo que puede ocupar mucho.
pub fn save_compact<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write(path, serde_json::to_vec(value).map_err(|e| AppError::other(e.to_string()))?)
}

fn write(path: &Path, json: Vec<u8>) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| local_error(dir, e))?;
    }
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, json).map_err(|e| local_error(&temp, e))?;
    std::fs::rename(&temp, path).map_err(|e| local_error(path, e))
}
