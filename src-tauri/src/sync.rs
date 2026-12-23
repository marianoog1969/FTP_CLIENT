//! Sincronización de carpetas: primero se comparan y después se aplica lo que el usuario elija.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::{join, Entry, EntryKind},
    error::{local_error, AppError, Result},
    local::{self, safe_name},
    marks::Marks,
    session::{timed, Session},
    transfer::{is_ours, Deletion, Direction, Plan, PlannedFile, PARTIAL},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// El servidor queda como este equipo.
    Upload,
    /// Este equipo queda como el servidor.
    Download,
    /// En cada archivo gana la versión más reciente. No borra nada.
    Both,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub mode: Mode,
    pub local_dir: PathBuf,
    pub remote_dir: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Upload,
    Download,
    DeleteLocal,
    DeleteRemote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// No está en el destino.
    Missing,
    /// El origen es más reciente.
    Newer,
    /// El tamaño es distinto y no se sabe cuál es más reciente.
    Size,
    /// El destino es más reciente: copiarlo perdería esos cambios.
    TargetNewer,
    /// Sobra en el destino.
    Extra,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// Ruta relativa a las carpetas comparadas, con barras.
    pub path: String,
    pub action: Action,
    pub reason: Reason,
    pub is_dir: bool,
    pub size: u64,
    #[serde(skip)]
    modified: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub items: Vec<Item>,
    /// Archivos que ya están igual en los dos lados.
    pub same: usize,
    /// Lo que no se ha podido comparar, con su motivo.
    pub ignored: Vec<String>,
    #[serde(skip)]
    local_dir: PathBuf,
    #[serde(skip)]
    remote_dir: String,
    /// Carpetas que existen en cada lado, para saber cuáles hay que crear.
    #[serde(skip)]
    remote_dirs: HashSet<String>,
}

impl Comparison {
    /// Carpeta que recibe los cambios de una subida o de una bajada.
    pub fn target(&self, direction: Direction) -> String {
        match direction {
            Direction::Upload => self.remote_dir.clone(),
            Direction::Download => self.local_dir.to_string_lossy().into_owned(),
        }
    }
}

/// Diferencia de fechas que se considera la misma: SFTP y FTP redondean a segundos.
const SAME_TIME: i64 = 2000;

fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn local_path(root: &Path, relative: &str) -> PathBuf {
    relative.split('/').filter(|p| !p.is_empty()).fold(root.to_path_buf(), |path, part| path.join(part))
}

fn remote_path(root: &str, relative: &str) -> String {
    if relative.is_empty() {
        root.to_owned()
    } else {
        join(root, relative)
    }
}

/// Lista una carpeta local sin pasar nada por alto: lo que faltara parecería borrado.
fn list_local(path: &Path) -> Result<Vec<Entry>> {
    let expected = std::fs::read_dir(path).map_err(|e| local_error(path, e))?.count();
    let entries = local::list(path)?;
    if entries.len() < expected {
        return Err(AppError::other(format!("No se puede leer todo el contenido de {}.", path.display())));
    }
    Ok(entries)
}

/// Compara las dos carpetas. Un fallo al leer cualquiera de ellas anula la comparación entera:
/// a medias, lo que no se ha leído se tomaría por algo que falta o que sobra.
pub async fn compare(session: &Session, marks: &Marks, request: &Request) -> Result<Comparison> {
    let mut found = Comparison {
        items: Vec::new(),
        same: 0,
        ignored: Vec::new(),
        local_dir: request.local_dir.clone(),
        remote_dir: request.remote_dir.clone(),
        remote_dirs: HashSet::from([String::new()]),
    };
    // Carpetas por comparar, y en qué lados existen.
    let mut pending = vec![(String::new(), true, true)];
    while let Some((dir, in_local, in_remote)) = pending.pop() {
        let mut locals = Vec::new();
        if in_local {
            let path = local_path(&request.local_dir, &dir);
            locals = tokio::task::spawn_blocking(move || list_local(&path))
                .await
                .map_err(|e| AppError::other(e.to_string()))??;
            locals.retain(|e| !e.name.ends_with(PARTIAL));
        }
        let mut remotes = Vec::new();
        if in_remote {
            remotes = session.list(&remote_path(&request.remote_dir, &dir)).await?.1;
            found.remote_dirs.insert(dir.clone());
        }
        let empty = locals.is_empty() && remotes.is_empty();
        if empty && in_local != in_remote {
            let action = if in_local { Action::Upload } else { Action::Download };
            found.items.push(Item {
                path: dir,
                action,
                reason: Reason::Missing,
                is_dir: true,
                size: 0,
                modified: None,
            });
            continue;
        }

        // Windows no distingue mayúsculas, así que se emparejan sin ellas.
        let mut names: BTreeMap<String, (Vec<Entry>, Vec<Entry>)> = BTreeMap::new();
        for entry in locals {
            names.entry(entry.name.to_lowercase()).or_default().0.push(entry);
        }
        for entry in remotes {
            names.entry(entry.name.to_lowercase()).or_default().1.push(entry);
        }
        for (_, (mut local, mut remote)) in names {
            let name = local.first().or(remote.first()).expect("hay al menos uno").name.clone();
            let path = child(&dir, &name);
            let problem = if local.len() > 1 || remote.len() > 1 {
                Some("hay varios nombres que solo se diferencian en las mayúsculas")
            } else if local.iter().chain(&remote).any(|e| e.name != name) {
                Some("el nombre no tiene las mismas mayúsculas en los dos lados")
            } else if local.iter().chain(&remote).any(|e| e.is_link || e.kind == EntryKind::Link) {
                Some("es un enlace")
            } else if safe_name(&name) != name {
                Some("Windows no admite ese nombre")
            } else if let ([l], [r]) = (&local[..], &remote[..]) {
                (l.kind != r.kind).then_some("en un lado es un archivo y en el otro, una carpeta")
            } else {
                None
            };
            if let Some(problem) = problem {
                found.ignored.push(format!("{path}: {problem}."));
                continue;
            }
            let (local, remote) = (local.pop(), remote.pop());
            let is_dir = local.as_ref().or(remote.as_ref()).is_some_and(|e| e.kind == EntryKind::Dir);
            let extra = match request.mode {
                Mode::Upload if local.is_none() => Some(Action::DeleteRemote),
                Mode::Download if remote.is_none() => Some(Action::DeleteLocal),
                _ => None,
            };
            if let Some(action) = extra {
                let size = local.or(remote).map_or(0, |e| if is_dir { 0 } else { e.size });
                found.items.push(Item { path, action, reason: Reason::Extra, is_dir, size, modified: None });
            } else if is_dir {
                pending.push((path, local.is_some(), remote.is_some()));
            } else {
                compare_file(session, marks, request, &mut found, path, local, remote).await?;
            }
        }
    }
    found.items.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

async fn compare_file(
    session: &Session,
    marks: &Marks,
    request: &Request,
    found: &mut Comparison,
    path: String,
    local: Option<Entry>,
    remote: Option<Entry>,
) -> Result<()> {
    let (action, reason, source) = match (local, remote) {
        (Some(local), None) => (Action::Upload, Reason::Missing, local),
        (None, Some(remote)) => (Action::Download, Reason::Missing, remote),
        (None, None) => return Ok(()),
        (Some(local), Some(mut remote)) => {
            let remote_file = remote_path(&request.remote_dir, &path);
            let local_file = local_path(&request.local_dir, &path);
            if request.mode != Mode::Download && is_ours(session, marks, &local_file, &remote_file) {
                // Nuestra propia subida a medias: su fecha es de hoy, pero no es una versión nueva.
                remote.modified = None;
                remote.size = u64::MAX;
            } else {
                remote.modified = exact_time(session, &remote_file, remote.modified).await?;
            }
            // Positivo si la copia local es más reciente.
            let age = local.modified.zip(remote.modified).map(|(l, r)| l - r);
            let same_size = local.size == remote.size;
            let action = match request.mode {
                Mode::Upload => Action::Upload,
                Mode::Download => Action::Download,
                Mode::Both if remote.size == u64::MAX => Action::Upload,
                Mode::Both => match age {
                    Some(age) if age.abs() > SAME_TIME => {
                        if age > 0 { Action::Upload } else { Action::Download }
                    }
                    _ if same_size => {
                        found.same += 1;
                        return Ok(());
                    }
                    _ => {
                        found.ignored.push(format!("{path}: es distinto, pero no se sabe cuál es más reciente."));
                        return Ok(());
                    }
                },
            };
            let lead = age.map(|age| if action == Action::Upload { age } else { -age });
            let reason = match lead {
                Some(lead) if lead > SAME_TIME => Reason::Newer,
                _ if same_size => {
                    found.same += 1;
                    return Ok(());
                }
                Some(lead) if lead < -SAME_TIME => Reason::TargetNewer,
                _ => Reason::Size,
            };
            (action, reason, if action == Action::Upload { local } else { remote })
        }
    };
    found.items.push(Item {
        path,
        action,
        reason,
        is_dir: false,
        size: source.size,
        modified: source.modified,
    });
    Ok(())
}

/// Los listados clásicos de FTP no dan los segundos ni la zona horaria: se pregunta la fecha.
async fn exact_time(session: &Session, path: &str, listed: Option<i64>) -> Result<Option<i64>> {
    let mut lease = session.browse().await?;
    if lease.client().exact_times() {
        return lease.finish(Ok(listed));
    }
    let result = timed(lease.client().stat(path)).await;
    Ok(lease.finish(result)?.and_then(|s| s.modified))
}

/// Convierte los elementos elegidos en una subida y una bajada, si hacen falta.
pub fn plans(found: &Comparison, chosen: &[usize]) -> Result<Vec<Plan>> {
    let mut upload = Plan::new(Direction::Upload);
    let mut download = Plan::new(Direction::Download);
    // Ordenadas, para crear cada carpeta después de la que la contiene.
    let mut remote_dirs: BTreeSet<String> = BTreeSet::new();
    let mut local_dirs: BTreeSet<String> = BTreeSet::new();
    let mut items: Vec<&Item> = chosen.iter().filter_map(|i| found.items.get(*i)).collect();
    items.sort_by(|a, b| a.path.cmp(&b.path));
    items.dedup_by(|a, b| a.path == b.path);

    for item in items {
        let local = local_path(&found.local_dir, &item.path);
        let remote = remote_path(&found.remote_dir, &item.path);
        let parents = item.path.match_indices('/').map(|(i, _)| item.path[..i].to_owned());
        let own = item.is_dir.then(|| item.path.clone());
        match item.action {
            Action::Upload => {
                remote_dirs.extend(parents.chain(own).filter(|d| !found.remote_dirs.contains(d)));
                if !item.is_dir {
                    let exists = item.reason != Reason::Missing;
                    upload.push(PlannedFile::new(local, remote, item.size, item.modified, exists))?;
                }
            }
            Action::Download => {
                local_dirs.extend(parents.chain(own));
                if !item.is_dir {
                    let exists = item.reason != Reason::Missing;
                    download.push(PlannedFile::new(local, remote, item.size, item.modified, exists))?;
                }
            }
            Action::DeleteLocal => download.deletions.push(Deletion::Local(local)),
            Action::DeleteRemote => {
                let (dir, name) = match item.path.rsplit_once('/') {
                    Some((dir, name)) => (remote_path(&found.remote_dir, dir), name),
                    None => (found.remote_dir.clone(), item.path.as_str()),
                };
                upload.deletions.push(Deletion::Remote { dir, name: name.to_owned() });
            }
        }
    }
    upload.remote_dirs = remote_dirs.iter().map(|d| remote_path(&found.remote_dir, d)).collect();
    download.local_dirs = local_dirs.iter().map(|d| local_path(&found.local_dir, d)).collect();
    Ok([upload, download].into_iter().filter(|p| !p.is_empty()).collect())
}
