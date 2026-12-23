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

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{join, Entry, EntryKind, RemoteClient, Stat},
    error::{local_error, AppError, Result},
    local::{self, safe_name, unique},
    marks::{local_stat, Mark, Marks},
    ops,
    session::{timed, Session, TransferLease, MAX_CONNECTIONS},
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Status {
    Pending,
    Done,
    /// El usuario ha preferido no reemplazarlo.
    Skipped,
    Failed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub direction: Direction,
    pub local_dirs: Vec<PathBuf>,
    pub remote_dirs: Vec<String>,
    files: Vec<PlannedFile>,
    /// Elementos que sobran en el destino. Se borran al final y solo si todo se ha copiado. No se
    /// guardan con la cola: días después puede que ya no sobren.
    #[serde(skip)]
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Lo que se está copiando a la vez.
    pub current: Vec<String>,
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

    /// Lo que tiene sentido guardar para otro día. `None` si ya no queda nada por copiar.
    pub fn to_keep(&self) -> Option<Self> {
        let left = |f: &PlannedFile| matches!(f.status, Status::Pending | Status::Failed(_));
        if !self.files.iter().any(left) {
            return None;
        }
        let mut kept = self.clone();
        if !kept.deletions.is_empty() {
            kept.deletions.clear();
            kept.skipped.push("Lo que sobra en el destino no se ha borrado. Vuelve a sincronizar.".into());
        }
        Some(kept)
    }

    /// Hay archivos a medio copiar que limpiar.
    fn has_partial(&self) -> bool {
        self.files.iter().any(|f| f.started && f.status == Status::Pending)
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

    /// Nombres de los primeros archivos ya copiados.
    pub fn copied(&self, most: usize) -> Vec<String> {
        self.files.iter().filter(|f| f.status == Status::Done).take(most).map(|f| f.name()).collect()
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
    ($lease:ident, $step:ident, $attempt:expr) => {{
        let mut attempts = 0;
        loop {
            let before = $step.moved();
            match $attempt.await {
                Err(e) if e.is_lost() => {
                    $lease.discard();
                    $step.restart();
                    if $step.moved() > before {
                        attempts = 0;
                    }
                    if !wait_to_retry($step.meter, attempts, &e).await {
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

/// Lleva la cuenta de un trabajo y avisa a la interfaz sin saturarla.
struct Meter<'a> {
    state: Mutex<MeterState>,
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

impl<'a> Meter<'a> {
    fn new(plan: &Plan, report: &'a (dyn Fn(Snapshot) + Send + Sync)) -> Self {
        let wanted = |f: &&PlannedFile| f.status != Status::Skipped;
        let closed = |f: &&PlannedFile| matches!(f.status, Status::Done | Status::Failed(_));
        Self {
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
            report,
        }
    }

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

    /// Empieza un archivo.
    fn start(&self, name: String) -> Step<'_> {
        self.update(true, |s| {
            s.snapshot.current.push(name.clone());
            s.snapshot.notice = None;
        });
        Step { meter: self, name, bytes: AtomicU64::new(0), moved: AtomicU64::new(0) }
    }

    /// Empieza algo que no es copiar un archivo.
    fn task(&self, notice: &str) -> Step<'_> {
        self.notice(notice.into());
        Step { meter: self, name: String::new(), bytes: AtomicU64::new(0), moved: AtomicU64::new(0) }
    }

    fn notice(&self, text: String) {
        self.update(true, |s| {
            s.samples.clear();
            s.snapshot.notice = Some(text);
        });
    }
}

/// La cuenta de un solo archivo, por si hay que descontarlo.
struct Step<'a> {
    meter: &'a Meter<'a>,
    name: String,
    bytes: AtomicU64,
    moved: AtomicU64,
}

impl Step<'_> {
    fn add(&self, bytes: u64) {
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        self.moved.fetch_add(bytes, Ordering::Relaxed);
        self.meter.update(false, |s| {
            s.snapshot.bytes_done += bytes;
            s.snapshot.notice = None;
            s.moved += bytes;
        });
    }

    /// Cuenta la parte del archivo que ya estaba copiada.
    fn already(&self, bytes: u64) {
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        self.meter.update(true, |s| s.snapshot.bytes_done += bytes);
    }

    /// Cierra el archivo contando su tamaño previsto, haya ido bien o mal.
    fn finish(&self, planned: u64) {
        let counted = self.bytes.swap(0, Ordering::Relaxed);
        self.meter.update(true, |s| {
            let s = &mut s.snapshot;
            s.files_done += 1;
            s.bytes_done = (s.bytes_done - counted + planned).min(s.bytes_total);
        });
    }

    fn restart(&self) {
        let counted = self.bytes.swap(0, Ordering::Relaxed);
        self.meter.update(true, |s| s.snapshot.bytes_done -= counted);
    }

    fn moved(&self) -> u64 {
        self.moved.load(Ordering::Relaxed)
    }
}

impl Drop for Step<'_> {
    fn drop(&mut self) {
        let mut state = self.meter.state.lock().unwrap();
        let current = &mut state.snapshot.current;
        if let Some(at) = current.iter().position(|n| *n == self.name) {
            current.remove(at);
        }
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
    plan: &Mutex<Plan>,
    mut signal: watch::Receiver<Signal>,
    report: &(dyn Fn(Snapshot) + Send + Sync),
) -> Outcome {
    let crew = Crew::new(session, marks, plan, report);
    let end = tokio::select! {
        biased;
        reason = stopped(&mut signal) => {
            if reason == Signal::Pause { End::Paused } else { End::Cancelled }
        }
        end = crew.work() => end,
    };
    // Aquí ya se han cerrado las conexiones en uso: cortadas a medias, no eran fiables.
    if end == End::Cancelled && plan.lock().unwrap().has_partial() {
        crew.clean_started().await;
    }
    let notes = crew.notes.into_inner().unwrap();
    plan.lock().unwrap().outcome(end, notes)
}

/// Cancela un trabajo sin conexión con el servidor. Devuelve lo que no se ha podido limpiar.
pub fn abandon(marks: &Marks, plan: &Mutex<Plan>, server_key: &str) -> Vec<String> {
    let mut plan = plan.lock().unwrap();
    let direction = plan.direction;
    let mut notes = Vec::new();
    for file in plan.files.iter_mut().filter(|f| f.started && f.status == Status::Pending) {
        marks.forget(&target_key(server_key, direction, file));
        match direction {
            Direction::Download => drop(std::fs::remove_file(partial_path(&file.local))),
            Direction::Upload => notes.push(incomplete(&file.remote)),
        }
        file.started = false;
    }
    notes
}

/// Las conexiones que se reparten los archivos de un trabajo. Todas van en la misma tarea: al
/// soltarla se paran a la vez.
struct Crew<'a> {
    session: &'a Session,
    marks: &'a Marks,
    /// Se bloquea solo un instante, para poder guardarlo mientras se ejecuta.
    plan: &'a Mutex<Plan>,
    direction: Direction,
    meter: Meter<'a>,
    notes: Mutex<Vec<String>>,
    turns: Mutex<Turns>,
    /// Alguien ha terminado un archivo o lo ha devuelto.
    changed: Notify,
    /// Ya no quedan archivos que repartir.
    drained: CancellationToken,
}

#[derive(Default)]
struct Turns {
    /// Hasta aquí ya se ha repartido todo.
    next: usize,
    /// Archivos que alguien ha dejado al perder la conexión.
    returned: Vec<usize>,
    busy: usize,
}

impl<'a> Crew<'a> {
    fn new(
        session: &'a Session,
        marks: &'a Marks,
        plan: &'a Mutex<Plan>,
        report: &'a (dyn Fn(Snapshot) + Send + Sync),
    ) -> Self {
        let (direction, meter) = {
            let plan = plan.lock().unwrap();
            (plan.direction, Meter::new(&plan, report))
        };
        Self {
            session,
            marks,
            plan,
            direction,
            meter,
            notes: Mutex::default(),
            turns: Mutex::default(),
            changed: Notify::new(),
            drained: CancellationToken::new(),
        }
    }

    fn note(&self, text: String) {
        self.notes.lock().unwrap().push(text);
    }

    async fn work(&self) -> End {
        let mut lease = match self.first_lease().await {
            Ok(lease) => lease,
            Err(e) => return End::Stopped(e.to_string()),
        };
        if let Err(e) = self.make_dirs(&mut lease).await {
            return End::Stopped(e.to_string());
        }
        let pending = {
            let plan = self.plan.lock().unwrap();
            plan.files.iter().filter(|f| f.status == Status::Pending).count()
        };
        let helpers = (1..pending.min(MAX_CONNECTIONS)).map(|_| self.help());
        let (lead, _) = tokio::join!(self.copy_files(&mut lease, true), join_all(helpers));
        if self.plan.lock().unwrap().files.iter().any(|f| f.status == Status::Pending) {
            let reason = lead.err().map(|e| e.to_string());
            return End::Stopped(reason.unwrap_or_else(|| "Se ha perdido la conexión.".into()));
        }
        if let Err(e) = self.delete_extra(&mut lease).await {
            return End::Stopped(e.to_string());
        }
        lease.keep();
        End::Done
    }

    /// Conexión principal del trabajo, insistiendo si el servidor no responde.
    async fn first_lease(&self) -> Result<TransferLease<'a>> {
        let mut attempts = 0;
        loop {
            match self.session.connected_lease().await {
                Err(e) if e.is_lost() && wait_to_retry(&self.meter, attempts, &e).await => attempts += 1,
                result => return result,
            }
        }
    }

    async fn make_dirs(&self, lease: &mut TransferLease<'_>) -> Result<()> {
        let (local_dirs, remote_dirs) = {
            let plan = self.plan.lock().unwrap();
            (plan.local_dirs.clone(), plan.remote_dirs.clone())
        };
        for dir in &local_dirs {
            if let Err(e) = std::fs::create_dir_all(dir) {
                self.note(local_error(dir, e).to_string());
            }
        }
        if remote_dirs.is_empty() {
            return Ok(());
        }
        let step = self.meter.task("Creando carpetas…");
        let mut failed = Vec::new();
        for dir in remote_dirs {
            match with_retries!(lease, step, make_remote_dir(lease, &dir)) {
                Ok(()) => {}
                Err(e @ AppError::Other { .. }) => {
                    self.note(format!("{dir}: {e}"));
                    failed.push(dir);
                }
                Err(e) => return Err(e),
            }
        }
        // Solo quedan las que han fallado, para probar otra vez si se reintenta.
        self.plan.lock().unwrap().remote_dirs = failed;
        Ok(())
    }

    /// Ayuda con otra conexión, cuando haya turno para abrirla.
    async fn help(&self) {
        let lease = tokio::select! {
            lease = self.session.extra_lease() => lease,
            _ = self.drained.cancelled() => None,
        };
        if let Some(mut lease) = lease {
            if self.copy_files(&mut lease, false).await.is_ok() {
                lease.keep();
            }
        }
    }

    /// Copia archivos hasta que no queden. El error es el que impide seguir con esta conexión.
    async fn copy_files(&self, lease: &mut TransferLease<'_>, lead: bool) -> Result<()> {
        while let Some((index, file)) = self.take(lead).await {
            let step = self.meter.start(file.name());
            let result = with_retries!(lease, step, copy_file(self, lease, &file, &step));
            let status = match result {
                Ok(()) => Status::Done,
                // Un error de disco o de permisos es de este archivo; los demás, de la conexión.
                Err(e @ AppError::Other { .. }) => {
                    self.clean_partial(lease, &file).await;
                    Status::Failed(e.to_string())
                }
                Err(e) => {
                    self.done(index, None);
                    return Err(e);
                }
            };
            step.finish(file.size);
            self.done(index, Some(status));
            if !lead && self.session.over_limit() {
                break;
            }
        }
        Ok(())
    }

    /// Siguiente archivo. La conexión principal espera a las demás, por si devuelven alguno.
    async fn take(&self, lead: bool) -> Option<(usize, PlannedFile)> {
        loop {
            {
                let mut plan = self.plan.lock().unwrap();
                let mut turns = self.turns.lock().unwrap();
                let index = turns.returned.pop().or_else(|| {
                    let ahead = &plan.files[turns.next..];
                    let found = ahead.iter().position(|f| f.status == Status::Pending);
                    let index = found.map(|at| turns.next + at);
                    turns.next = index.map_or(plan.files.len(), |i| i + 1);
                    index
                });
                if let Some(index) = index {
                    turns.busy += 1;
                    plan.files[index].started = true;
                    return Some((index, plan.files[index].clone()));
                }
                self.drained.cancel();
                if !lead || turns.busy == 0 {
                    return None;
                }
            }
            self.changed.notified().await;
        }
    }

    /// Anota cómo ha acabado un archivo, o lo devuelve para que lo siga otro.
    fn done(&self, index: usize, status: Option<Status>) {
        {
            let mut plan = self.plan.lock().unwrap();
            let mut turns = self.turns.lock().unwrap();
            turns.busy -= 1;
            match status {
                Some(status) => {
                    plan.files[index].status = status;
                    plan.files[index].started = false;
                }
                None => turns.returned.push(index),
            }
        }
        self.changed.notify_one();
    }

    async fn delete_extra(&self, lease: &mut TransferLease<'_>) -> Result<()> {
        let (nothing, failed) = {
            let plan = self.plan.lock().unwrap();
            let failed = plan.files.iter().any(|f| matches!(f.status, Status::Failed(_)));
            (plan.deletions.is_empty(), failed || !self.notes.lock().unwrap().is_empty())
        };
        if nothing {
            return Ok(());
        }
        if failed {
            self.note("No se ha borrado nada en el destino porque ha habido fallos al copiar.".into());
            return Ok(());
        }
        let step = self.meter.task("Borrando lo que sobra…");
        loop {
            let Some(deletion) = self.plan.lock().unwrap().deletions.last().cloned() else { return Ok(()) };
            match with_retries!(lease, step, delete(lease, &deletion)) {
                Ok(problems) => problems.into_iter().for_each(|p| self.note(p)),
                Err(e @ AppError::Other { .. }) => self.note(e.to_string()),
                Err(e) => return Err(e),
            }
            self.plan.lock().unwrap().deletions.pop();
        }
    }

    async fn clean_started(&self) {
        let started: Vec<(usize, PlannedFile)> = {
            let plan = self.plan.lock().unwrap();
            let files = plan.files.iter().cloned().enumerate();
            files.filter(|(_, f)| f.started && f.status == Status::Pending).collect()
        };
        let mut lease = self.session.urgent_lease().await;
        for (index, file) in started {
            self.clean_partial(&mut lease, &file).await;
            self.plan.lock().unwrap().files[index].started = false;
        }
        lease.keep();
    }

    /// Quita lo que ha dejado a medias la copia de un archivo.
    async fn clean_partial(&self, lease: &mut TransferLease<'_>, file: &PlannedFile) {
        self.marks.forget(&self.target_key(file));
        match self.direction {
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
            Direction::Upload if file.exists => self.note(incomplete(&file.remote)),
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

    fn target_key(&self, file: &PlannedFile) -> String {
        target_key(&self.session.ctx.server_key(), self.direction, file)
    }
}

fn incomplete(remote: &str) -> String {
    format!("{remote}: puede haber quedado incompleto en el servidor. Vuelve a subirlo.")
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
    crew: &Crew<'_>,
    lease: &mut TransferLease<'_>,
    file: &PlannedFile,
    step: &Step<'_>,
) -> Result<()> {
    let client = lease.client().await?;
    let result = match crew.direction {
        Direction::Upload => upload(crew, client, file, step).await,
        Direction::Download => download(crew, client, file, step).await,
    };
    match result {
        // Sin el registro, el segundo intento empieza el archivo desde el principio.
        Err(AppError::CannotResume) => {
            (crew.session.ctx.log)(format!("{}: no se puede reanudar, se empieza de nuevo", file.name()));
            step.restart();
            crew.marks.forget(&crew.target_key(file));
            match crew.direction {
                Direction::Upload => upload(crew, client, file, step).await,
                Direction::Download => download(crew, client, file, step).await,
            }
        }
        other => other,
    }
}

fn target_key(server_key: &str, direction: Direction, file: &PlannedFile) -> String {
    match direction {
        Direction::Upload => format!("{server_key} {}", file.remote),
        Direction::Download => file.local.to_string_lossy().into_owned(),
    }
}

async fn upload(
    crew: &Crew<'_>,
    client: &mut dyn RemoteClient,
    file: &PlannedFile,
    step: &Step<'_>,
) -> Result<()> {
    let (marks, target) = (crew.marks, crew.target_key(file));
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
    step.already(offset);
    client.upload(&file.local, &file.remote, offset, &|bytes| step.add(bytes)).await?;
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
    crew: &Crew<'_>,
    client: &mut dyn RemoteClient,
    file: &PlannedFile,
    step: &Step<'_>,
) -> Result<()> {
    let (marks, target) = (crew.marks, crew.target_key(file));
    let partial = partial_path(&file.local);
    let stat = if file.size >= RESUMABLE || !client.exact_times() {
        timed(client.stat(&file.remote)).await?
    } else {
        Some(Stat { size: file.size, modified: file.modified })
    };
    let mark = stat
        .filter(|s| s.size >= RESUMABLE)
        .and_then(|stat| Mark::new(&remote_key(crew.session, &file.remote), stat));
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
    step.already(offset);
    if offset == 0 || stat.is_none_or(|s| s.size != offset) {
        client.download(&file.remote, &partial, offset, &|bytes| step.add(bytes)).await?;
    }
    tokio::fs::rename(&partial, &file.local).await.map_err(|e| local_error(&file.local, e))?;
    marks.forget(&target);
    if let Some(modified) = stat.and_then(|s| s.modified) {
        local::set_modified(&file.local, modified);
    }
    Ok(())
}
