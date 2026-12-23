//! Archivos de este equipo.

use std::path::{Path, PathBuf};

use crate::{
    engine::{Entry, EntryKind},
    error::{local_error, Result},
};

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
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64),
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
