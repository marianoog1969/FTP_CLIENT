//! Operaciones sobre archivos del servidor que recorren carpetas enteras.

use serde::{Deserialize, Serialize};

use crate::{
    engine::{join, parent, Entry, EntryKind, RemoteClient},
    error::{AppError, Result},
    session::timed,
};

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub done: usize,
    pub problems: Vec<String>,
}

impl Report {
    /// Anota el resultado de un elemento. Solo una conexión caída interrumpe el recorrido.
    fn note(&mut self, path: &str, result: Result<()>) -> Result<bool> {
        match result {
            Ok(()) => {
                self.done += 1;
                Ok(true)
            }
            Err(e) if matches!(e, AppError::Other { .. }) => {
                self.problems.push(format!("{path}: {e}"));
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// Solo los elementos elegidos.
    Selected,
    /// También el contenido de las carpetas.
    All,
    Files,
    Dirs,
}

async fn chosen(client: &mut dyn RemoteClient, dir: &str, names: &[String]) -> Result<Vec<Entry>> {
    let (_, entries) = timed(client.list(dir)).await?;
    Ok(entries.into_iter().filter(|e| names.contains(&e.name)).collect())
}

/// Borra los elementos indicados y el contenido de las carpetas. Los enlaces se borran sin
/// entrar en ellos.
pub async fn delete(client: &mut dyn RemoteClient, dir: &str, names: &[String]) -> Result<Report> {
    enum Step {
        Visit(String, Entry),
        /// Carpeta ya recorrida, con los problemas que había al entrar.
        Leave(String, usize),
    }
    let mut report = Report::default();
    let mut steps: Vec<Step> =
        chosen(client, dir, names).await?.into_iter().map(|e| Step::Visit(join(dir, &e.name), e)).collect();

    while let Some(step) = steps.pop() {
        match step {
            Step::Visit(path, entry) if entry.kind != EntryKind::Dir || entry.is_link => {
                let result = timed(client.remove_file(&path)).await;
                report.note(&path, result)?;
            }
            Step::Visit(path, _) => {
                // Si el servidor disfraza los enlaces de carpetas, entrar en uno borraría lo que
                // hay al otro lado. Borrarlo como archivo quita un enlace y falla con una carpeta.
                if client.hides_links() {
                    match timed(client.remove_file(&path)).await {
                        Ok(()) => {
                            report.done += 1;
                            continue;
                        }
                        Err(e) if e.is_lost() => return Err(e),
                        Err(_) => {}
                    }
                }
                match timed(client.list(&path)).await {
                    Ok((_, children)) => {
                        steps.push(Step::Leave(path.clone(), report.problems.len()));
                        steps.extend(children.into_iter().map(|e| Step::Visit(join(&path, &e.name), e)));
                    }
                    Err(e) => {
                        report.note(&path, Err(e))?;
                    }
                }
            }
            // Si algo de dentro no se ha podido borrar, la carpeta tampoco: no hace falta repetirlo.
            Step::Leave(_, before) if report.problems.len() > before => {}
            Step::Leave(path, _) => {
                let result = timed(client.remove_dir(&path)).await;
                report.note(&path, result)?;
            }
        }
    }
    Ok(report)
}

pub async fn chmod(
    client: &mut dyn RemoteClient,
    dir: &str,
    names: &[String],
    mode: u32,
    scope: Scope,
) -> Result<Report> {
    let mut report = Report::default();
    let mut pending: Vec<(String, Entry)> =
        chosen(client, dir, names).await?.into_iter().map(|e| (join(dir, &e.name), e)).collect();
    let mut dirs = Vec::new();
    let mut top = pending.len();

    while let Some((path, entry)) = pending.pop() {
        // Las carpetas elegidas se cuentan desde el fondo de la pila.
        let selected = pending.len() < top;
        top = top.min(pending.len());
        // En los enlaces cambiaría los permisos del destino, que puede estar en otra parte.
        if entry.is_link && !selected {
            continue;
        }
        let is_dir = entry.kind == EntryKind::Dir;
        if is_dir && scope != Scope::Selected && !entry.is_link {
            match timed(client.list(&path)).await {
                Ok((_, children)) => {
                    pending.extend(children.into_iter().map(|e| (join(&path, &e.name), e)))
                }
                Err(e) => {
                    report.note(&path, Err(e))?;
                }
            }
        }
        match (is_dir, scope) {
            (true, Scope::Files) | (false, Scope::Dirs) => {}
            // Al final y de dentro afuera: podrían quedar sin permiso para entrar en ellas.
            (true, _) => dirs.push(path),
            (false, _) => {
                let result = timed(client.chmod(&path, mode)).await;
                report.note(&path, result)?;
            }
        }
    }
    for path in dirs.iter().rev() {
        let result = timed(client.chmod(path, mode)).await;
        report.note(path, result)?;
    }
    Ok(report)
}

pub async fn rename(client: &mut dyn RemoteClient, from: &str, to: &str) -> Result<()> {
    // Muchos servidores FTP reemplazan el destino sin avisar.
    let (_, entries) = timed(client.list(parent(to))).await?;
    if entries.iter().any(|e| join(parent(to), &e.name) == to) {
        return Err(AppError::other("Ya existe un elemento con ese nombre."));
    }
    timed(client.rename(from, to)).await
}
