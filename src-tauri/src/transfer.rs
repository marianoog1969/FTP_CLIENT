//! Subidas y bajadas: primero se prepara un plan y después se ejecuta.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    engine::{join, Entry, EntryKind, RemoteClient, Stat},
    error::{local_error, AppError, Result},
    local::{self, safe_name, unique},
    marks::{local_stat, Mark, Marks},
    ops,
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Pending,
    Done,
    /// El usuario ha preferido no reemplazarlo.
    Skipped,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct PlannedFile {
    local: PathBuf,
    remote: String,
    size: u64,
    /// Fecha en el origen, si el listado la da con exactitud.
    modified: Option<i64>,
    exists: bool,
    status: Status,
    /// Puede haber dejado una copia a medias en el destino.
    started: bool,
}

impl PlannedFile {
    pub fn new(local: PathBuf, remote: String, size: u64, modified: Option<i64>, exists: bool) -> Self {
        Self { local, remote, size, modified, exists, status: Status::Pending, started: false }
    }
}

/// Lo que hay que copiar y lo que ya se ha copiado: se puede ejecutar por partes.
#[derive(Debug)]
pub struct Plan {
    pub direction: Direction,
    pub local_dirs: Vec<PathBuf>,
    pub remote_dirs: Vec<String>,
    files: Vec<PlannedFile>,
    /// Elementos que sobran en el destino. Se borran al final y solo si todo se ha copiado.
    pub deletions: Vec<Deletion>,
    /// Lo que no se puede copiar, con su motivo.
    skipped: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Deletion {
    /// Va a la papelera de Windows.
    Local(PathBuf),
    Remote { dir: String, name: String },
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
    /// Bytes por segundo en los últimos segundos.
    pub speed: Option<u64>,
    /// Motivo por el que está parada, mientras espera para reintentar.
    pub notice: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Run,
    Pause,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Done,
    Paused,
    Cancelled,
    /// No se ha podido seguir. Lo que falta continúa pendiente.
    Stopped(String),
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub end: End,
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub problems: Vec<String>,
}

/// A partir de este tamaño compensa poder reanudar un archivo.
const RESUMABLE: u64 = 1 << 20;
/// Al reanudar una subida se repite el final de lo que ya había: con SFTP puede haber escrituras
/// que nunca llegaron a completarse, y son como mucho las que se envían a la vez.
const REWRITE: u64 = 4 << 20;
/// Trozo final que se compara antes de reanudar una subida.
const TAIL: u64 = 64 << 10;
/// En redes muy rápidas se avisa también cada tantos bytes, sin esperar al reloj.
const REPORT_EVERY: u64 = 16 << 20;
/// Segundos de espera antes de cada reintento. La cuenta empieza de nuevo si se avanza.
const RETRY_DELAYS: [u64; 5] = [2, 5, 10, 20, 40];

const MAX_FILES: usize = 200_000;

impl Plan {
    pub fn new(direction: Direction) -> Self {
        Self {
            direction,
            local_dirs: Vec::new(),
            remote_dirs: Vec::new(),
            files: Vec::new(),
            deletions: Vec::new(),
            skipped: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.deletions.is_empty()
            && self.local_dirs.is_empty()
            && self.remote_dirs.is_empty()
    }

    pub fn resolve(&mut self, on_conflict: OnConflict) {
        if on_conflict == OnConflict::Skip {
            for file in self.files.iter_mut().filter(|f| f.exists) {
                file.status = Status::Skipped;
            }
        }
    }

    /// Deja lo que falló listo para otro intento.
    pub fn retry(&mut self) {
        for file in &mut self.files {
            if matches!(file.status, Status::Failed(_)) {
                file.status = Status::Pending;
            }
        }
    }

    fn outcome(&self, end: End, mut extra: Vec<String>) -> Outcome {
        let count = |wanted: fn(&Status) -> bool| self.files.iter().filter(|f| wanted(&f.status)).count();
        let mut problems = self.skipped.clone();
        problems.append(&mut extra);
        problems.extend(self.files.iter().filter_map(|f| match &f.status {
            Status::Failed(reason) => Some(format!("{}: {reason}", f.name())),
            _ => None,
        }));
        Outcome {
            end,
            copied: count(|s| *s == Status::Done),
            skipped: count(|s| *s == Status::Skipped),
            failed: count(|s| matches!(s, Status::Failed(_))),
            problems,
        }
    }

    pub fn summary(&self) -> PlanSummary {
        PlanSummary {
            files: self.files.len(),
            bytes: self.files.iter().map(|f| f.size).sum(),
            conflicts: self.files.iter().filter(|f| f.exists).map(|f| f.name()).collect(),
        }
    }

    pub fn push(&mut self, file: PlannedFile) -> Result<()> {
        if self.files.len() >= MAX_FILES {
            return Err(AppError::other("Hay demasiados archivos. Cópialos en varias veces."));
        }
        self.files.push(file);
        Ok(())
    }
}

impl PlannedFile {
    fn name(&self) -> String {
        self.local.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

/// Ejecuta algo que usa la conexión y lo repite, con esperas crecientes, si esta se cae.
/// Es una macro porque cada intento toma prestada la conexión de nuevo.
macro_rules! with_retries {
    ($lease:ident, $meter:ident, $attempt:expr) => {{
        let mut attempts = 0;
        loop {
            let before = $meter.moved();
            match $attempt.await {
                Err(e) if e.is_lost() => {
                    $lease.discard();
                    $meter.restart();
                    if $meter.moved() > before {
                        attempts = 0;
                    }
                    if !wait_to_retry($meter, attempts, &e).await {
                        break Err(e);
                    }
                    attempts += 1;
                }
                result => break result,
            }
        }
    }};
}

/// `marks` dice qué archivos del destino son nuestros y quedaron a medias: se continúan sin
/// preguntar si hay que reemplazarlos.
pub async fn plan(session: &Session, marks: &Marks, request: &Request) -> Result<Plan> {
    match request.direction {
        Direction::Upload => plan_upload(session, marks, request).await,
        Direction::Download => plan_download(session, request).await,
    }
}

async fn plan_download(session: &Session, request: &Request) -> Result<Plan> {
    let mut plan = Plan::new(request.direction);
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
                let exists = local.exists();
                plan.push(PlannedFile::new(local, remote, entry.size, entry.modified, exists))?;
            }
        }
    }
    Ok(plan)
}

async fn plan_upload(session: &Session, marks: &Marks, request: &Request) -> Result<Plan> {
    let mut plan = Plan::new(request.direction);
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
                let exists = there.is_some() && !is_ours(session, marks, &local, &remote);
                plan.push(PlannedFile::new(local, remote, meta.len(), local::modified(&meta), exists))?;
            }
        }
    }
    Ok(plan)
}

/// Identifica un archivo del servidor en los registros de archivos a medias.
pub fn remote_key(session: &Session, remote: &str) -> String {
    format!("{} {remote}", session.ctx.server_key())
}

/// Lo que hay en el servidor es una subida de este mismo archivo que quedó a medias.
pub fn is_ours(session: &Session, marks: &Marks, local: &Path, remote: &str) -> bool {
    local_stat(local)
        .and_then(|stat| Mark::new(&local.to_string_lossy(), stat))
        .is_some_and(|mark| marks.matches(&remote_key(session, remote), &mark))
}

/// Lleva la cuenta y avisa a la interfaz sin saturarla.
struct Meter<'a> {
    state: Mutex<MeterState>,
    /// Bytes del archivo en curso, por si hay que descontarlos.
    file_bytes: AtomicU64,
    report: &'a (dyn Fn(Snapshot) + Send + Sync),
}

struct MeterState {
    snapshot: Snapshot,
    reported: Instant,
    reported_moved: u64,
    /// Bytes que han viajado de verdad, sin contar lo que ya estaba al reanudar.
    moved: u64,
    samples: VecDeque<(Instant, u64)>,
}

impl Meter<'_> {
    fn update(&self, force: bool, change: impl FnOnce(&mut MeterState)) {
        let mut state = self.state.lock().unwrap();
        change(&mut state);
        let now = Instant::now();
        let quiet = now - state.reported < Duration::from_millis(120);
        if force || !quiet || state.moved - state.reported_moved >= REPORT_EVERY {
            state.reported = now;
            state.reported_moved = state.moved;
            let moved = state.moved;
            state.samples.push_back((now, moved));
            while state.samples.len() > 2 && now - state.samples[0].0 > Duration::from_secs(5) {
                state.samples.pop_front();
            }
            let (since, before) = state.samples[0];
            let seconds = (now - since).as_secs_f64();
            state.snapshot.speed = (seconds >= 1.0).then(|| ((moved - before) as f64 / seconds) as u64);
            (self.report)(state.snapshot.clone());
        }
    }

    fn start(&self, name: String) {
        self.file_bytes.store(0, Ordering::Relaxed);
        self.update(true, |s| {
            s.snapshot.current = name;
            s.snapshot.notice = None;
        });
    }

    fn add(&self, bytes: u64) {
        self.file_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.update(false, |s| {
            s.snapshot.bytes_done += bytes;
            s.snapshot.notice = None;
            s.moved += bytes;
        });
    }

    /// Cuenta la parte del archivo que ya estaba copiada.
    fn already(&self, bytes: u64) {
        self.file_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.update(true, |s| s.snapshot.bytes_done += bytes);
    }

    /// Cierra el archivo contando su tamaño previsto, haya ido bien o mal.
    fn finish(&self, planned: u64) {
        let counted = self.file_bytes.swap(0, Ordering::Relaxed);
        self.update(true, |s| {
            let s = &mut s.snapshot;
            s.files_done += 1;
            s.bytes_done = (s.bytes_done - counted + planned).min(s.bytes_total);
        });
    }

    fn restart(&self) {
        let counted = self.file_bytes.swap(0, Ordering::Relaxed);
        self.update(true, |s| s.snapshot.bytes_done -= counted);
    }

    fn notice(&self, text: String) {
        self.update(true, |s| {
            s.samples.clear();
            s.snapshot.notice = Some(text);
        });
    }

    fn moved(&self) -> u64 {
        self.state.lock().unwrap().moved
    }
}

async fn stopped(signal: &mut watch::Receiver<Signal>) -> Signal {
    match signal.wait_for(|s| *s != Signal::Run).await {
        Ok(signal) => *signal,
        Err(_) => Signal::Cancel,
    }
}

/// Copia lo que falte del plan. Tras una pausa o un fallo se puede volver a llamar para seguir.
pub async fn run(
    session: &Session,
    marks: &Marks,
    plan: &mut Plan,
    mut signal: watch::Receiver<Signal>,
    report: &(dyn Fn(Snapshot) + Send + Sync),
) -> Outcome {
    let mut notes = Vec::new();
    let mut lease = tokio::select! {
        lease = session.lease() => lease,
        reason = stopped(&mut signal) => {
            let end = if reason == Signal::Pause { End::Paused } else { End::Cancelled };
            if end == End::Cancelled && plan.files.iter().any(|f| f.started && f.status == Status::Pending) {
                // Hay restos que limpiar, y para eso hace falta la conexión.
                let mut lease = session.lease().await;
                clean_started(session, marks, &mut lease, plan, &mut notes).await;
            }
            return plan.outcome(end, notes);
        }
    };
    let wanted = |f: &&PlannedFile| f.status != Status::Skipped;
    let closed = |f: &&PlannedFile| matches!(f.status, Status::Done | Status::Failed(_));
    let meter = Meter {
        state: Mutex::new(MeterState {
            snapshot: Snapshot {
                files_total: plan.files.iter().filter(wanted).count(),
                bytes_total: plan.files.iter().filter(wanted).map(|f| f.size).sum(),
                files_done: plan.files.iter().filter(closed).count(),
                bytes_done: plan.files.iter().filter(closed).map(|f| f.size).sum(),
                ..Default::default()
            },
            reported: Instant::now(),
            reported_moved: 0,
            moved: 0,
            samples: VecDeque::new(),
        }),
        file_bytes: AtomicU64::new(0),
        report,
    };

    let end = tokio::select! {
        end = work(session, marks, &mut lease, plan, &meter, &mut notes) => end,
        reason = stopped(&mut signal) => {
            // El trabajo se ha cortado en cualquier punto: esa conexión ya no es fiable.
            lease.discard();
            if reason == Signal::Pause { End::Paused } else { End::Cancelled }
        }
    };
    if end == End::Cancelled {
        clean_started(session, marks, &mut lease, plan, &mut notes).await;
    }
    plan.outcome(end, notes)
}

async fn work(
    session: &Session,
    marks: &Marks,
    lease: &mut TransferLease<'_>,
    plan: &mut Plan,
    meter: &Meter<'_>,
    notes: &mut Vec<String>,
) -> End {
    for dir in &plan.local_dirs {
        if let Err(e) = std::fs::create_dir_all(dir) {
            notes.push(local_error(dir, e).to_string());
        }
    }
    let mut dirs = Vec::new();
    for dir in &plan.remote_dirs {
        match with_retries!(lease, meter, make_remote_dir(lease, dir)) {
            Ok(()) => {}
            Err(e @ AppError::Other { .. }) => {
                notes.push(format!("{dir}: {e}"));
                dirs.push(dir.clone());
            }
            Err(e) => return End::Stopped(e.to_string()),
        }
    }
    // Solo quedan las que han fallado, para probar otra vez si se reintenta.
    plan.remote_dirs = dirs;

    let direction = plan.direction;
    for file in plan.files.iter_mut().filter(|f| f.status == Status::Pending) {
        meter.start(file.name());
        file.started = true;
        let result = with_retries!(lease, meter, copy_file(session, marks, lease, direction, file, meter));
        match result {
            Ok(()) => file.status = Status::Done,
            // Un error de disco o de permisos es de este archivo; los demás, de la conexión.
            Err(e @ AppError::Other { .. }) => {
                file.status = Status::Failed(e.to_string());
                clean_partial(session, marks, lease, direction, file, notes).await;
            }
            Err(e) => return End::Stopped(e.to_string()),
        }
        file.started = false;
        meter.finish(file.size);
    }

    if !plan.deletions.is_empty() {
        if plan.files.iter().any(|f| matches!(f.status, Status::Failed(_))) || !notes.is_empty() {
            notes.push("No se ha borrado nada en el destino porque ha habido fallos al copiar.".into());
            return End::Done;
        }
        meter.start("Borrando lo que sobra".into());
        while let Some(deletion) = plan.deletions.last().cloned() {
            match with_retries!(lease, meter, delete(lease, &deletion)) {
                Ok(mut problems) => notes.append(&mut problems),
                Err(e @ AppError::Other { .. }) => notes.push(e.to_string()),
                Err(e) => return End::Stopped(e.to_string()),
            }
            plan.deletions.pop();
        }
    }
    End::Done
}

/// Pausa antes de volver a intentar algo tras un corte. Devuelve falso si ya no quedan intentos.
async fn wait_to_retry(meter: &Meter<'_>, attempt: usize, error: &AppError) -> bool {
    let Some(seconds) = RETRY_DELAYS.get(attempt) else { return false };
    for left in (1..=*seconds).rev() {
        meter.notice(format!("{error} Reintento {} de {} en {left} s", attempt + 1, RETRY_DELAYS.len()));
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    meter.notice("Reconectando…".into());
    true
}

async fn make_remote_dir(lease: &mut TransferLease<'_>, dir: &str) -> Result<()> {
    let client = lease.client().await?;
    match timed(client.mkdir(dir)).await {
        // Puede haberla creado otra transferencia, o un intento cuya respuesta se perdió.
        Err(e) if !e.is_lost() => match timed(client.list(dir)).await {
            Ok(_) => Ok(()),
            Err(lost) if lost.is_lost() => Err(lost),
            Err(_) => Err(e),
        },
        other => other,
    }
}

async fn delete(lease: &mut TransferLease<'_>, deletion: &Deletion) -> Result<Vec<String>> {
    match deletion {
        Deletion::Local(path) => local::recycle(vec![path.clone()]).await.map(|()| Vec::new()),
        Deletion::Remote { dir, name } => {
            let report = ops::delete(lease.client().await?, dir, std::slice::from_ref(name)).await?;
            Ok(report.problems)
        }
    }
}

/// Las descargas se escriben aparte y sustituyen al destino solo cuando están completas.
fn partial_path(local: &Path) -> PathBuf {
    let mut name = local.file_name().unwrap_or_default().to_owned();
    name.push(PARTIAL);
    local.with_file_name(name)
}

pub const PARTIAL: &str = ".parcial";

async fn copy_file(
    session: &Session,
    marks: &Marks,
    lease: &mut TransferLease<'_>,
    direction: Direction,
    file: &PlannedFile,
    meter: &Meter<'_>,
) -> Result<()> {
    let client = lease.client().await?;
    let result = match direction {
        Direction::Upload => upload(session, marks, client, file, meter).await,
        Direction::Download => download(session, marks, client, file, meter).await,
    };
    match result {
        // Sin el registro, el segundo intento empieza el archivo desde el principio.
        Err(AppError::CannotResume) => {
            (session.ctx.log)(format!("{}: no se puede reanudar, se empieza de nuevo", file.name()));
            meter.restart();
            marks.forget(&target_key(session, direction, file));
            match direction {
                Direction::Upload => upload(session, marks, client, file, meter).await,
                Direction::Download => download(session, marks, client, file, meter).await,
            }
        }
        other => other,
    }
}

fn target_key(session: &Session, direction: Direction, file: &PlannedFile) -> String {
    match direction {
        Direction::Upload => remote_key(session, &file.remote),
        Direction::Download => file.local.to_string_lossy().into_owned(),
    }
}

async fn upload(
    session: &Session,
    marks: &Marks,
    client: &mut dyn RemoteClient,
    file: &PlannedFile,
    meter: &Meter<'_>,
) -> Result<()> {
    let target = target_key(session, Direction::Upload, file);
    let stat = local_stat(&file.local);
    let mark = stat
        .filter(|s| s.size >= RESUMABLE)
        .and_then(|stat| Mark::new(&file.local.to_string_lossy(), stat));
    let mut offset = 0;
    match (mark, stat) {
        (Some(mark), Some(stat)) => {
            if marks.matches(&target, &mark) {
                offset = upload_offset(client, file, stat.size).await?;
            }
            marks.set(&target, mark);
        }
        _ => marks.forget(&target),
    }
    meter.already(offset);
    client.upload(&file.local, &file.remote, offset, &|bytes| meter.add(bytes)).await?;
    marks.forget(&target);
    if let Some(modified) = stat.and_then(|s| s.modified) {
        timed(client.set_modified(&file.remote, modified)).await?;
    }
    Ok(())
}

/// Desde dónde seguir una subida. Cero si lo que hay en el servidor no es el principio del archivo.
async fn upload_offset(client: &mut dyn RemoteClient, file: &PlannedFile, size: u64) -> Result<u64> {
    let there = match timed(client.stat(&file.remote)).await? {
        Some(Stat { size: there, .. }) if there > REWRITE && there <= size => there,
        _ => return Ok(0),
    };
    let from = there - TAIL;
    let theirs = match timed(client.read_tail(&file.remote, from)).await {
        Ok(tail) => tail,
        Err(e) if e.is_lost() => return Err(e),
        Err(_) => return Ok(0),
    };
    let ours = read_range(&file.local, from, TAIL).await.map_err(|e| local_error(&file.local, e))?;
    Ok(if ours == theirs { there - REWRITE } else { 0 })
}

async fn read_range(path: &Path, from: u64, length: u64) -> std::io::Result<Vec<u8>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(path).await?;
    file.seek(std::io::SeekFrom::Start(from)).await?;
    let mut bytes = Vec::new();
    file.take(length).read_to_end(&mut bytes).await?;
    Ok(bytes)
}

async fn download(
    session: &Session,
    marks: &Marks,
    client: &mut dyn RemoteClient,
    file: &PlannedFile,
    meter: &Meter<'_>,
) -> Result<()> {
    let target = target_key(session, Direction::Download, file);
    let partial = partial_path(&file.local);
    let stat = if file.size >= RESUMABLE || !client.exact_times() {
        timed(client.stat(&file.remote)).await?
    } else {
        Some(Stat { size: file.size, modified: file.modified })
    };
    let mark = stat
        .filter(|s| s.size >= RESUMABLE)
        .and_then(|stat| Mark::new(&remote_key(session, &file.remote), stat));
    let mut offset = 0;
    match (mark, stat) {
        (Some(mark), Some(stat)) => {
            if marks.matches(&target, &mark) {
                offset = local_stat(&partial).map(|p| p.size).filter(|p| *p <= stat.size).unwrap_or(0);
            }
            marks.set(&target, mark);
        }
        _ => marks.forget(&target),
    }
    meter.already(offset);
    if offset == 0 || stat.is_none_or(|s| s.size != offset) {
        client.download(&file.remote, &partial, offset, &|bytes| meter.add(bytes)).await?;
    }
    tokio::fs::rename(&partial, &file.local).await.map_err(|e| local_error(&file.local, e))?;
    marks.forget(&target);
    if let Some(modified) = stat.and_then(|s| s.modified) {
        local::set_modified(&file.local, modified);
    }
    Ok(())
}

async fn clean_started(
    session: &Session,
    marks: &Marks,
    lease: &mut TransferLease<'_>,
    plan: &mut Plan,
    notes: &mut Vec<String>,
) {
    let direction = plan.direction;
    for file in plan.files.iter_mut().filter(|f| f.started && f.status == Status::Pending) {
        clean_partial(session, marks, lease, direction, file, notes).await;
        file.started = false;
    }
}

async fn clean_partial(
    session: &Session,
    marks: &Marks,
    lease: &mut TransferLease<'_>,
    direction: Direction,
    file: &PlannedFile,
    notes: &mut Vec<String>,
) {
    marks.forget(&target_key(session, direction, file));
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
        Direction::Upload if file.exists => notes.push(format!(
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
