//! Subidas y bajadas: primero se prepara un plan y después se ejecuta.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{join, Entry, EntryKind},
    error::{local_error, AppError, Result},
    local::{safe_name, unique},
    session::{timed, Session, TransferLease},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub direction: Direction,
    /// Carpeta de la que salen los elementos.
    pub source_dir: String,
    pub names: Vec<String>,
    pub target_dir: String,
}

#[derive(Debug, Clone)]
struct PlannedFile {
    local: PathBuf,
    remote: String,
    size: u64,
    exists: bool,
}

#[derive(Debug, Default)]
pub struct Plan {
    local_dirs: Vec<PathBuf>,
    remote_dirs: Vec<String>,
    files: Vec<PlannedFile>,
    /// Lo que no se puede copiar, con su motivo.
    skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummary {
    pub files: usize,
    pub bytes: u64,
    /// Nombres de los archivos que ya existen en el destino.
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnConflict {
    Overwrite,
    Skip,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub current: String,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub copied: usize,
    pub skipped: usize,
    pub cancelled: bool,
    pub problems: Vec<String>,
}

const MAX_FILES: usize = 200_000;

impl Plan {
    pub fn summary(&self) -> PlanSummary {
        PlanSummary {
            files: self.files.len(),
            bytes: self.files.iter().map(|f| f.size).sum(),
            conflicts: self.files.iter().filter(|f| f.exists).map(|f| f.remote_or_local_name()).collect(),
        }
    }

    fn push(&mut self, file: PlannedFile) -> Result<()> {
        if self.files.len() >= MAX_FILES {
            return Err(AppError::other("Hay demasiados archivos. Cópialos en varias veces."));
        }
        self.files.push(file);
        Ok(())
    }
}

impl PlannedFile {
    fn remote_or_local_name(&self) -> String {
        self.local.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

pub async fn plan(session: &Session, request: &Request) -> Result<Plan> {
    match request.direction {
        Direction::Upload => plan_upload(session, request).await,
        Direction::Download => plan_download(session, request).await,
    }
}

async fn plan_download(session: &Session, request: &Request) -> Result<Plan> {
    let mut plan = Plan::default();
    let wanted: HashSet<&str> = request.names.iter().map(String::as_str).collect();
    let (root, entries) = session.list(&request.source_dir).await?;
    let entries: Vec<Entry> = entries.into_iter().filter(|e| wanted.contains(e.name.as_str())).collect();
    // Windows no distingue mayúsculas: dos nombres del servidor pueden chocar entre sí.
    let mut used: HashSet<String> = HashSet::new();
    let mut pending = vec![(root, PathBuf::from(&request.target_dir), entries, true)];

    while let Some((remote_dir, local_dir, entries, top)) = pending.pop() {
        for entry in entries {
            let remote = join(&remote_dir, &entry.name);
            let local = unique(local_dir.join(safe_name(&entry.name)), |p| {
                used.contains(&p.to_string_lossy().to_lowercase())
            });
            used.insert(local.to_string_lossy().to_lowercase());
            if entry.kind == EntryKind::Dir {
                // Un enlace dentro de una carpeta podría apuntar a su madre y no acabar nunca.
                if entry.is_link && !top {
                    plan.skipped.push(format!("{remote}: es un enlace a otra carpeta."));
                    continue;
                }
                let (real, children) = session.list(&remote).await?;
                plan.local_dirs.push(local.clone());
                pending.push((real, local, children, false));
            } else {
                plan.push(PlannedFile { exists: local.exists(), local, remote, size: entry.size })?;
            }
        }
    }
    Ok(plan)
}

async fn plan_upload(session: &Session, request: &Request) -> Result<Plan> {
    let mut plan = Plan::default();
    let source = PathBuf::from(&request.source_dir);
    let roots: Vec<PathBuf> = request.names.iter().map(|n| source.join(n)).collect();
    let mut pending = vec![(request.target_dir.clone(), roots, true, true)];

    while let Some((remote_dir, items, remote_exists, top)) = pending.pop() {
        let present: HashMap<String, EntryKind> = if remote_exists {
            let (_, entries) = session.list(&remote_dir).await?;
            entries.into_iter().map(|e| (e.name, e.kind)).collect()
        } else {
            HashMap::new()
        };
        for local in items {
            let Some(name) = local.file_name().and_then(|n| n.to_str()) else {
                plan.skipped.push(format!("{}: el nombre no es válido.", local.display()));
                continue;
            };
            let remote = join(&remote_dir, name);
            let is_link = std::fs::symlink_metadata(&local).is_ok_and(|m| m.file_type().is_symlink());
            let meta = match std::fs::metadata(&local) {
                Ok(meta) => meta,
                Err(e) => {
                    plan.skipped.push(local_error(&local, e).to_string());
                    continue;
                }
            };
            let there = present.get(name).copied();
            if meta.is_dir() {
                if is_link && !top {
                    plan.skipped.push(format!("{}: es un enlace a otra carpeta.", local.display()));
                    continue;
                }
                if there == Some(EntryKind::File) {
                    plan.skipped.push(format!("{remote}: ya hay un archivo con ese nombre en el servidor."));
                    continue;
                }
                let children = match std::fs::read_dir(&local) {
                    Ok(items) => items.flatten().map(|i| i.path()).collect(),
                    Err(e) => {
                        plan.skipped.push(local_error(&local, e).to_string());
                        continue;
                    }
                };
                if there.is_none() {
                    plan.remote_dirs.push(remote.clone());
                }
                pending.push((remote, children, there.is_some(), false));
            } else if there == Some(EntryKind::Dir) {
                plan.skipped.push(format!("{remote}: ya hay una carpeta con ese nombre en el servidor."));
            } else {
                plan.push(PlannedFile { local, remote, size: meta.len(), exists: there.is_some() })?;
            }
        }
    }
    Ok(plan)
}

/// Lleva la cuenta y avisa a la interfaz sin saturarla.
struct Meter<'a> {
    state: Mutex<(Snapshot, Instant)>,
    /// Bytes del archivo en curso, por si hay que descontarlos.
    file_bytes: AtomicU64,
    report: &'a (dyn Fn(Snapshot) + Send + Sync),
}

impl Meter<'_> {
    fn update(&self, force: bool, change: impl FnOnce(&mut Snapshot)) {
        let mut state = self.state.lock().unwrap();
        change(&mut state.0);
        if force || state.1.elapsed() >= Duration::from_millis(120) {
            state.1 = Instant::now();
            (self.report)(state.0.clone());
        }
    }

    fn start(&self, name: String) {
        self.file_bytes.store(0, Ordering::Relaxed);
        self.update(true, |s| s.current = name);
    }

    fn add(&self, bytes: u64) {
        self.file_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.update(false, |s| s.bytes_done += bytes);
    }

    /// Cierra el archivo contando su tamaño previsto, haya ido bien o mal.
    fn finish(&self, planned: u64) {
        let counted = self.file_bytes.swap(0, Ordering::Relaxed);
        self.update(true, |s| {
            s.files_done += 1;
            s.bytes_done = (s.bytes_done - counted + planned).min(s.bytes_total);
        });
    }

    fn restart(&self) {
        let counted = self.file_bytes.swap(0, Ordering::Relaxed);
        self.update(true, |s| s.bytes_done -= counted);
    }
}

pub async fn run(
    session: &Session,
    direction: Direction,
    plan: Plan,
    on_conflict: OnConflict,
    cancel: &CancellationToken,
    report: &(dyn Fn(Snapshot) + Send + Sync),
) -> Outcome {
    let mut outcome = Outcome { problems: plan.skipped, ..Default::default() };
    let (files, omitted): (Vec<_>, Vec<_>) =
        plan.files.into_iter().partition(|f| !(f.exists && on_conflict == OnConflict::Skip));
    outcome.skipped = omitted.len();

    let mut lease = tokio::select! {
        lease = session.lease() => lease,
        _ = cancel.cancelled() => {
            outcome.cancelled = true;
            return outcome;
        }
    };
    let meter = Meter {
        state: Mutex::new((
            Snapshot {
                files_total: files.len(),
                bytes_total: files.iter().map(|f| f.size).sum(),
                ..Default::default()
            },
            Instant::now(),
        )),
        file_bytes: AtomicU64::new(0),
        report,
    };

    for dir in &plan.local_dirs {
        if let Err(e) = std::fs::create_dir_all(dir) {
            outcome.problems.push(local_error(dir, e).to_string());
        }
    }
    for dir in &plan.remote_dirs {
        let made = tokio::select! {
            made = make_remote_dir(&mut lease, dir) => made,
            _ = cancel.cancelled() => Err(AppError::Cancelled),
        };
        match made {
            Ok(()) => {}
            Err(AppError::Cancelled) => {
                lease.discard();
                outcome.cancelled = true;
                return outcome;
            }
            Err(e) => {
                let fatal = !matches!(e, AppError::Other { .. });
                outcome.problems.push(format!("{dir}: {e}"));
                if fatal {
                    return outcome;
                }
            }
        }
    }

    for file in &files {
        meter.start(file.remote_or_local_name());
        let mut attempts = 0;
        let result = loop {
            attempts += 1;
            let result = tokio::select! {
                result = copy_file(&mut lease, direction, file, &meter) => result,
                _ = cancel.cancelled() => Err(AppError::Cancelled),
            };
            match &result {
                Err(e) if e.is_lost() || matches!(e, AppError::Cancelled) => lease.discard(),
                _ => {}
            }
            match &result {
                Err(e) if e.is_lost() && attempts < 2 => meter.restart(),
                _ => break result,
            }
        };
        match result {
            Ok(()) => outcome.copied += 1,
            Err(e) => {
                let cancelled = matches!(e, AppError::Cancelled);
                // Un error de disco o de permisos es de este archivo; los demás, de la conexión.
                let fatal = !matches!(e, AppError::Other { .. });
                clean_partial(&mut lease, direction, file, &mut outcome).await;
                if cancelled {
                    outcome.cancelled = true;
                    return outcome;
                }
                outcome.problems.push(format!("{}: {e}", file.remote_or_local_name()));
                if fatal {
                    return outcome;
                }
            }
        }
        meter.finish(file.size);
    }
    outcome
}

async fn make_remote_dir(lease: &mut TransferLease<'_>, dir: &str) -> Result<()> {
    let result = timed(lease.client().await?.mkdir(dir)).await;
    match result {
        Err(e) if e.is_lost() => {
            lease.discard();
            timed(lease.client().await?.mkdir(dir)).await
        }
        other => other,
    }
}

/// Las descargas se escriben aparte y sustituyen al destino solo cuando están completas.
fn partial_path(local: &Path) -> PathBuf {
    let mut name = local.file_name().unwrap_or_default().to_owned();
    name.push(".parcial");
    local.with_file_name(name)
}

async fn copy_file(
    lease: &mut TransferLease<'_>,
    direction: Direction,
    file: &PlannedFile,
    meter: &Meter<'_>,
) -> Result<()> {
    let progress = |bytes| meter.add(bytes);
    let client = lease.client().await?;
    match direction {
        Direction::Upload => client.upload(&file.local, &file.remote, &progress).await.map(|_| ()),
        Direction::Download => {
            let partial = partial_path(&file.local);
            client.download(&file.remote, &partial, &progress).await?;
            tokio::fs::rename(&partial, &file.local)
                .await
                .map_err(|e| local_error(&file.local, e))
        }
    }
}

async fn clean_partial(
    lease: &mut TransferLease<'_>,
    direction: Direction,
    file: &PlannedFile,
    outcome: &mut Outcome,
) {
    match direction {
        Direction::Download => {
            // El archivo puede seguir abierto un instante tras cancelar.
            let partial = partial_path(&file.local);
            for _ in 0..10 {
                match tokio::fs::remove_file(&partial).await {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        tokio::time::sleep(Duration::from_millis(50)).await
                    }
                    _ => break,
                }
            }
        }
        Direction::Upload if file.exists => outcome.problems.push(format!(
            "{}: puede haber quedado incompleto en el servidor. Vuelve a subirlo.",
            file.remote
        )),
        Direction::Upload => {
            let removing = async {
                if let Ok(client) = lease.client().await {
                    let _ = client.remove_file(&file.remote).await;
                }
            };
            if tokio::time::timeout(Duration::from_secs(10), removing).await.is_err() {
                lease.discard();
            }
        }
    }
}
