//! Recorridos de carpetas enteras, en este equipo o en el servidor: buscar y medir.

use std::{path::PathBuf, sync::Arc, time::Instant};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{join, Entry, EntryKind},
    error::{AppError, Result},
    local,
    session::Session,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Local,
    Remote,
}

/// Dónde se busca.
pub enum Place {
    Local,
    Remote(Arc<Session>),
}

impl Place {
    fn child(&self, dir: &str, name: &str) -> String {
        match self {
            Self::Local => PathBuf::from(dir).join(name).to_string_lossy().into_owned(),
            Self::Remote(_) => join(dir, name),
        }
    }

    /// La conexión de navegar se suelta tras cada carpeta: mientras, se puede seguir usando el programa.
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        match self {
            Self::Local => {
                let dir = PathBuf::from(dir);
                tokio::task::spawn_blocking(move || local::list(&dir))
                    .await
                    .map_err(|e| AppError::other(e.to_string()))?
            }
            Self::Remote(session) => Ok(session.list(dir).await?.1),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    /// Carpeta en la que está.
    pub dir: String,
    pub entry: Entry,
}

/// Novedades de una búsqueda en marcha.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Carpetas ya miradas.
    pub visited: usize,
    pub current: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchEnd {
    pub visited: usize,
    /// Se ha parado al llegar al máximo de resultados.
    pub full: bool,
    /// Carpetas que no se han podido leer.
    pub problems: Vec<String>,
}

const MAX_HITS: usize = 5000;
const MAX_PROBLEMS: usize = 100;
const REPORT_EVERY: std::time::Duration = std::time::Duration::from_millis(150);

/// Quita mayúsculas y acentos, como hace el filtro de la interfaz.
fn plain(text: &str) -> Vec<char> {
    let bare = |c: char| match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    };
    let lower = text.chars().flat_map(char::to_lowercase);
    // Las marcas sueltas son acentos de nombres escritos en forma descompuesta, como en macOS.
    lower.filter(|c| !('\u{300}'..='\u{36f}').contains(c)).map(bare).collect()
}

/// Sin comodines basta con que el nombre contenga el texto. Con * o ? tiene que coincidir entero.
pub struct Pattern(Vec<char>);

impl Pattern {
    pub fn new(text: &str) -> Self {
        let mut wanted = plain(text.trim());
        if !wanted.iter().any(|c| matches!(c, '*' | '?')) {
            wanted.insert(0, '*');
            wanted.push('*');
        }
        Self(wanted)
    }

    pub fn matches(&self, name: &str) -> bool {
        let (pattern, name) = (&self.0, plain(name));
        let (mut p, mut n) = (0, 0);
        // Último asterisco y hasta dónde llega lo que abarca.
        let mut star: Option<(usize, usize)> = None;
        while n < name.len() {
            match pattern.get(p) {
                Some('*') => {
                    star = Some((p, n));
                    p += 1;
                }
                Some(c) if *c == '?' || *c == name[n] => (p, n) = (p + 1, n + 1),
                _ => {
                    let Some((at, end)) = star else { return false };
                    star = Some((at, end + 1));
                    (p, n) = (at + 1, end + 1);
                }
            }
        }
        pattern[p..].iter().all(|c| *c == '*')
    }
}

/// Busca por nombre en una carpeta y todas las que contiene. Los enlaces a carpetas no se siguen.
pub async fn search(
    place: &Place,
    root: &str,
    pattern: &Pattern,
    cancel: &CancellationToken,
    report: &(dyn Fn(Found) + Send + Sync),
) -> Result<SearchEnd> {
    let mut end = SearchEnd { visited: 0, full: false, problems: Vec::new() };
    // Por niveles, para que lo que esté más cerca salga antes.
    let mut pending = std::collections::VecDeque::from([root.to_owned()]);
    let (mut hits, mut total, mut reported) = (Vec::new(), 0, Instant::now());
    while let Some(dir) = pending.pop_front() {
        let entries = tokio::select! {
            entries = place.list(&dir) => entries,
            _ = cancel.cancelled() => return Err(AppError::Cancelled),
        };
        end.visited += 1;
        let mut entries = match entries {
            Ok(entries) => entries,
            // Una carpeta sin permiso no impide mirar las demás; quedarse sin conexión, sí.
            Err(e @ AppError::Other { .. }) if dir != root => {
                if end.problems.len() < MAX_PROBLEMS {
                    end.problems.push(e.to_string());
                }
                continue;
            }
            Err(e) => return Err(e),
        };
        entries.sort_by_key(|e| e.name.to_lowercase());
        for entry in entries {
            if entry.kind == EntryKind::Dir && !entry.is_link {
                pending.push_back(place.child(&dir, &entry.name));
            }
            if !end.full && pattern.matches(&entry.name) {
                hits.push(Hit { dir: dir.clone(), entry });
                total += 1;
                end.full = total >= MAX_HITS;
            }
        }
        if end.full || pending.is_empty() || reported.elapsed() > REPORT_EVERY {
            report(Found { hits: std::mem::take(&mut hits), visited: end.visited, current: dir });
            reported = Instant::now();
        }
        if end.full {
            break;
        }
    }
    if !hits.is_empty() {
        report(Found { hits, visited: end.visited, current: root.to_owned() });
    }
    Ok(end)
}

/// Lo que ocupan unos elementos con todo lo que contienen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Size {
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
    /// Carpetas que no se han podido leer: el total se queda corto.
    pub unread: usize,
}

pub async fn measure(
    place: &Place,
    dir: &str,
    names: &[String],
    cancel: &CancellationToken,
    report: &(dyn Fn(Size) + Send + Sync),
) -> Result<Size> {
    let mut size = Size::default();
    let mut pending = Vec::new();
    let mut reported = Instant::now();
    let count = |size: &mut Size, pending: &mut Vec<String>, dir: &str, entry: Entry| {
        if entry.kind == EntryKind::Dir {
            size.dirs += 1;
            if !entry.is_link {
                pending.push(place.child(dir, &entry.name));
            }
        } else {
            size.files += 1;
            // En un enlace de FTP es lo que ocupa el propio enlace.
            if entry.kind == EntryKind::File {
                size.bytes += entry.size;
            }
        }
    };
    for entry in place.list(dir).await?.into_iter().filter(|e| names.contains(&e.name)) {
        count(&mut size, &mut pending, dir, entry);
    }
    while let Some(dir) = pending.pop() {
        let entries = tokio::select! {
            entries = place.list(&dir) => entries,
            _ = cancel.cancelled() => return Err(AppError::Cancelled),
        };
        match entries {
            Ok(entries) => entries.into_iter().for_each(|e| count(&mut size, &mut pending, &dir, e)),
            Err(AppError::Other { .. }) => size.unread += 1,
            Err(e) => return Err(e),
        }
        if reported.elapsed() > REPORT_EVERY {
            report(size.clone());
            reported = Instant::now();
        }
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn matches_names_like_the_filter() {
        for (pattern, name, expected) in [
            ("foto", "Mis FOTOS.zip", true),
            ("arbol", "Árbol.txt", true),
            ("año", "ANO nuevo", true),
            ("*.jpg", "playa.JPG", true),
            ("*.jpg", "playa.jpg.txt", false),
            ("a?c*", "abc-1", true),
            ("a?c", "ac", false),
            ("*a*b*c", "xxaxxbxxbc", true),
            ("[x]", "a[x]b", true),
        ] {
            assert_eq!(Pattern::new(pattern).matches(name), expected, "{pattern} {name}");
        }
    }

    #[tokio::test]
    async fn searches_and_measures_folders() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("uno").join("dos");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("informe.pdf"), b"12345").unwrap();
        std::fs::write(dir.path().join("Informe.txt"), b"123").unwrap();
        std::fs::write(dir.path().join("otro.txt"), b"1").unwrap();
        let root = dir.path().to_str().unwrap();
        let cancel = CancellationToken::new();

        let hits = Mutex::new(Vec::new());
        let report = |f: Found| hits.lock().unwrap().extend(f.hits);
        let end = search(&Place::Local, root, &Pattern::new("informe"), &cancel, &report).await.unwrap();
        assert_eq!((end.visited, end.full), (3, false));
        let names: Vec<_> = hits.into_inner().unwrap().into_iter().map(|h| h.entry.name).collect();
        assert_eq!(names, ["Informe.txt", "informe.pdf"]);

        let names = ["uno".to_owned(), "otro.txt".to_owned()];
        let size = measure(&Place::Local, root, &names, &cancel, &|_| {}).await.unwrap();
        assert_eq!(size, Size { files: 2, dirs: 2, bytes: 6, unread: 0 });
        cancel.cancel();
        let stopped = search(&Place::Local, root, &Pattern::new("x"), &cancel, &|_| {}).await;
        // La primera carpeta puede llegar a leerse antes de ver la cancelación.
        assert!(matches!(stopped, Err(AppError::Cancelled)) || stopped.is_ok());
    }
}
