//! Archivos de este equipo.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{
    engine::{Entry, EntryKind},
    error::{local_error, AppError, Result},
};

/// Fecha de modificación en milisegundos desde 1970.
pub fn modified(meta: &std::fs::Metadata) -> Option<i64> {
    let time = meta.modified().ok()?;
    Some(time.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

/// Da a una descarga la fecha del original. Si no se puede, se queda con la de hoy.
pub fn set_modified(path: &Path, modified: i64) {
    let Ok(ms) = u64::try_from(modified) else { return };
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms);
    let _ = std::fs::OpenOptions::new().write(true).open(path).and_then(|f| f.set_modified(time));
}

pub fn list(path: &Path) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in std::fs::read_dir(path).map_err(|e| local_error(path, e))? {
        let Ok(item) = item else { continue };
        let Ok(link) = item.file_type() else { continue };
        // Un nombre que no se puede representar tampoco se podría abrir después.
        let Ok(name) = item.file_name().into_string() else { continue };
        // Sigue los enlaces; si están rotos se muestra el propio enlace.
        let Ok(meta) = std::fs::metadata(item.path()).or_else(|_| item.metadata()) else { continue };
        entries.push(Entry {
            hidden: is_hidden(&name, &meta),
            name,
            kind: if meta.is_dir() { EntryKind::Dir } else { EntryKind::File },
            is_link: link.is_symlink(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: modified(&meta),
            permissions: None,
        });
    }
    Ok(entries)
}

#[cfg(windows)]
fn is_hidden(_name: &str, meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    meta.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: &std::fs::Metadata) -> bool {
    name.starts_with('.')
}

/// Unidades disponibles: `C:\`, `D:\`…
#[cfg(windows)]
pub fn drives() -> Vec<String> {
    let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .collect()
}

#[cfg(not(windows))]
pub fn drives() -> Vec<String> {
    vec!["/".into()]
}

/// Nombre de una unidad tal como lo muestra el Explorador: «Datos (D:)».
#[cfg(windows)]
pub fn drive_label(drive: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
    const FIXED: u32 = 3;
    let root: Vec<u16> = drive.encode_utf16().chain([0]).collect();
    let letter = drive.trim_end_matches('\\');
    let mut name = [0u16; 261];
    // Preguntar a una unidad de red caída o a un lector vacío puede tardar muchos segundos.
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    if kind == FIXED {
        unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                name.as_mut_ptr(),
                name.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
    }
    let end = name.iter().position(|c| *c == 0).unwrap_or(0);
    let label = String::from_utf16_lossy(&name[..end]);
    let label = match (label.as_str(), kind) {
        ("", 2) => "Unidad extraíble",
        ("", 4) => "Unidad de red",
        ("", 5) => "Unidad de CD",
        ("", _) => "Disco local",
        (label, _) => label,
    };
    format!("{label} ({letter})")
}

#[cfg(not(windows))]
pub fn drive_label(drive: &str) -> String {
    drive.to_owned()
}

/// Carpeta del árbol del panel local.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub name: String,
    pub path: String,
    /// Tiene subcarpetas, así que se puede desplegar.
    pub expandable: bool,
    pub kind: FolderKind,
}

/// Decide el icono.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderKind {
    Folder,
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
    Drive,
}

/// Subcarpetas visibles de `path`, como las muestra el Explorador.
pub fn folders(path: &Path) -> Result<Vec<Folder>> {
    let entries = list(path)?;
    Ok(entries
        .into_iter()
        .filter(|e| e.kind == EntryKind::Dir && !e.hidden)
        .map(|e| {
            let child = path.join(&e.name);
            Folder {
                expandable: has_folders(&child),
                path: child.to_string_lossy().into_owned(),
                name: e.name,
                kind: FolderKind::Folder,
            }
        })
        .collect())
}

fn has_folders(path: &Path) -> bool {
    let Ok(items) = std::fs::read_dir(path) else { return false };
    items.flatten().any(|item| {
        let Ok(kind) = item.file_type() else { return false };
        let is_dir = kind.is_dir() || (kind.is_symlink() && item.path().is_dir());
        let name = item.file_name();
        is_dir && !item.metadata().is_ok_and(|m| is_hidden(&name.to_string_lossy(), &m))
    })
}

pub fn rename(dir: &Path, from: &str, to: &str) -> Result<()> {
    let (source, target) = (dir.join(from), dir.join(to));
    // Cambiar solo las mayúsculas encuentra el propio archivo, y eso sí está permitido.
    if target.symlink_metadata().is_ok() && from.to_lowercase() != to.to_lowercase() {
        return Err(AppError::other("Ya existe un elemento con ese nombre."));
    }
    std::fs::rename(&source, &target).map_err(|e| local_error(&source, e))
}

/// Manda los elementos a la papelera de Windows.
pub async fn recycle(paths: Vec<PathBuf>) -> Result<()> {
    tokio::task::spawn_blocking(move || recycle_now(&paths))
        .await
        .map_err(|e| AppError::other(e.to_string()))?
}

#[cfg(windows)]
fn recycle_now(paths: &[PathBuf]) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
        FO_DELETE, SHFILEOPSTRUCTW,
    };
    // Lista de rutas separadas por ceros y terminada con otro más.
    let mut from: Vec<u16> = Vec::new();
    for path in paths {
        from.extend(path.as_os_str().encode_wide().chain([0]));
    }
    from.push(0);
    let mut operation: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    operation.wFunc = FO_DELETE;
    operation.pFrom = from.as_ptr();
    // La confirmación ya la ha pedido la aplicación. Windows solo pregunta si algo no cabe en la
    // papelera y se borraría para siempre.
    operation.fFlags =
        (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING) as u16;
    let code = unsafe { SHFileOperationW(&mut operation) };
    if operation.fAnyOperationsAborted != 0 {
        return Err(AppError::other("No se ha borrado todo: la operación se ha interrumpido."));
    }
    if code != 0 {
        return Err(AppError::other(format!(
            "Windows no ha podido borrar los elementos (código {code}). Puede que alguno esté en uso."
        )));
    }
    Ok(())
}

/// Fuera de Windows, donde la aplicación solo se desarrolla, no hay papelera.
#[cfg(not(windows))]
fn recycle_now(paths: &[PathBuf]) -> Result<()> {
    for path in paths {
        let is_dir = path.symlink_metadata().is_ok_and(|m| m.is_dir());
        let removed = if is_dir { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        removed.map_err(|e| local_error(path, e))?;
    }
    Ok(())
}

/// Convierte un nombre del servidor en uno válido para Windows, sin que pueda salir de su carpeta.
pub fn safe_name(name: &str) -> String {
    let mut safe: String = name
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    // Windows descarta los puntos y espacios finales.
    let kept = safe.trim_end_matches(['.', ' ']).len();
    let dropped = safe[kept..].chars().count();
    safe.truncate(kept);
    safe.extend(std::iter::repeat_n('_', dropped));

    let stem = safe.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || numbered("COM")
        || numbered("LPT")
        || safe.is_empty()
    {
        safe.insert(0, '_');
    }
    safe
}

/// Ruta libre: añade « (2)», « (3)»… mientras `taken` diga que está ocupada.
pub fn unique(path: PathBuf, taken: impl Fn(&Path) -> bool) -> PathBuf {
    if !taken(&path) {
        return path;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let extension = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|n| path.with_file_name(format!("{stem} ({n}){extension}")))
        .find(|p| !taken(p))
        .expect("siempre queda un número libre")
}

#[cfg(test)]
mod tests {
    use super::safe_name;

    #[test]
    fn makes_server_names_safe_for_windows() {
        for (from, to) in [
            ("informe.pdf", "informe.pdf"),
            (r"..\..\inicio.bat", ".._.._inicio.bat"),
            ("C:oculto", "C_oculto"),
            ("..", "__"),
            ("nota. ", "nota__"),
            ("con", "_con"),
            ("COM1.txt", "_COM1.txt"),
            ("común.txt", "común.txt"),
            ("", "_"),
        ] {
            assert_eq!(safe_name(from), to);
        }
    }
}
