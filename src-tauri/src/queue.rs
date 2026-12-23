//! Cola de transferencias. Los trabajos de una sesión se reparten sus conexiones por orden de
//! llegada. Lo que no se ha terminado se guarda, para continuarlo al volver a abrir el programa.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    engine::ConnectParams,
    error::{AppError, Result},
    marks::Marks,
    session::Session,
    store,
    transfer::{self, Direction, End, OnConflict, Plan, Signal, Snapshot},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Waiting,
    Running,
    Paused,
    Done,
    /// Se ha parado por un error y se puede reintentar.
    Failed,
    Cancelled,
}

/// Lo que la interfaz muestra de un trabajo.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: u64,
    /// Pestaña de la que salió.
    pub tab: u64,
    pub host: String,
    pub direction: Direction,
    pub label: String,
    /// Carpeta de destino.
    pub target: String,
    pub state: State,
    pub progress: Option<Snapshot>,
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub problems: Vec<String>,
    pub error: Option<String>,
    /// Lo que ha durado, sin contar las pausas.
    #[serde(default)]
    pub seconds: u64,
}

struct Job {
    /// Falta en los trabajos de otro día que aún no se han reanudado.
    session: Mutex<Option<Arc<Session>>>,
    account: ConnectParams,
    plan: Mutex<Plan>,
    /// Bloqueado mientras se ejecuta.
    running: tokio::sync::Mutex<()>,
    /// Ya se ha confirmado y está en la lista.
    listed: AtomicBool,
    signal: watch::Sender<Signal>,
    view: Mutex<JobView>,
}

/// Un trabajo tal como se guarda.
#[derive(Serialize, Deserialize)]
struct Saved {
    /// Sin contraseña.
    account: ConnectParams,
    view: JobView,
    plan: Plan,
}

type Emit = Arc<dyn Fn(JobView) + Send + Sync>;
/// Recibe el trabajo, lo que ha durado esta vez y los nombres de los primeros archivos copiados.
type Finished = Box<dyn Fn(&JobView, Duration, Vec<String>) + Send + Sync>;

pub struct Queue {
    pub marks: Arc<Marks>,
    jobs: Mutex<BTreeMap<u64, Arc<Job>>>,
    next: AtomicU64,
    emit: Emit,
    finished: Arc<OnceLock<Finished>>,
    path: PathBuf,
    /// Hay cambios sin guardar.
    dirty: Arc<AtomicBool>,
    saving: Mutex<()>,
}

/// Archivos que se nombran al terminar.
const NAMED: usize = 200;
const SAVE_EVERY: Duration = Duration::from_secs(5);

impl Queue {
    /// Recupera de `path` lo que quedó sin terminar la última vez, en pausa.
    pub fn open(path: PathBuf, marks: Arc<Marks>, emit: Emit) -> Self {
        let saved: Vec<Saved> = store::load(&path).unwrap_or_default();
        let dirty = Arc::new(AtomicBool::new(false));
        let flag = dirty.clone();
        let emit: Emit = Arc::new(move |view| {
            flag.store(true, Ordering::Relaxed);
            emit(view);
        });
        let mut jobs = BTreeMap::new();
        for (id, Saved { account, mut view, plan }) in (1..).zip(saved) {
            view.id = id;
            // Las pestañas de entonces ya no existen.
            view.tab = 0;
            let job = Job {
                session: Mutex::default(),
                account,
                plan: Mutex::new(plan),
                running: tokio::sync::Mutex::default(),
                listed: AtomicBool::new(true),
                signal: watch::Sender::new(Signal::Run),
                view: Mutex::new(view),
            };
            jobs.insert(id, Arc::new(job));
        }
        let next = AtomicU64::new(jobs.len() as u64 + 1);
        let finished = Arc::default();
        Self { marks, jobs: Mutex::new(jobs), next, emit, finished, path, dirty, saving: Mutex::default() }
    }

    /// Llama a `finished` cuando un trabajo termina, falla o se cancela, pero no cuando se pausa.
    pub fn on_finish(&self, finished: Finished) {
        let _ = self.finished.set(finished);
    }

    /// Está en marcha, en espera o en pausa.
    pub fn is_open(&self, id: u64) -> bool {
        self.job(id).is_ok_and(|j| {
            matches!(j.view.lock().unwrap().state, State::Waiting | State::Running | State::Paused)
        })
    }

    /// Lo que hay en la lista, por orden de llegada.
    pub fn list(&self) -> Vec<JobView> {
        let jobs = self.jobs.lock().unwrap();
        let listed = jobs.values().filter(|j| j.listed.load(Ordering::Relaxed));
        listed.map(|j| j.view.lock().unwrap().clone()).collect()
    }

    /// Guarda lo que quede por terminar.
    pub fn save(&self) -> Result<()> {
        let _saving = self.saving.lock().unwrap();
        self.dirty.store(false, Ordering::Relaxed);
        let jobs: Vec<Arc<Job>> = self.jobs.lock().unwrap().values().cloned().collect();
        let saved: Vec<Saved> = jobs.iter().filter_map(|j| j.to_save()).collect();
        store::save_compact(&self.path, &saved)
    }

    /// Va guardando los cambios, por si el programa se cierra de golpe.
    pub async fn autosave(self: Arc<Self>) {
        let mut pause = SAVE_EVERY;
        loop {
            tokio::time::sleep(pause).await;
            if !self.dirty.load(Ordering::Relaxed) {
                continue;
            }
            let queue = self.clone();
            let start = Instant::now();
            let _ = tokio::task::spawn_blocking(move || queue.save()).await;
            // Una cola enorme se guarda más de tarde en tarde.
            pause = SAVE_EVERY.max(start.elapsed() * 50);
        }
    }

    /// Cuenta con la que se conecta un trabajo, y si ya tiene sesión.
    pub fn account(&self, id: u64) -> Result<(ConnectParams, bool)> {
        let job = self.job(id)?;
        let has_session = job.session.lock().unwrap().is_some();
        Ok((job.account.clone(), has_session))
    }

    /// Guarda un trabajo a la espera de `start`.
    pub fn add(&self, tab: u64, session: Arc<Session>, plan: Plan, label: String, target: String) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let view = JobView {
            id,
            tab,
            host: session.ctx.params.host.clone(),
            direction: plan.direction,
            label,
            target,
            state: State::Waiting,
            progress: None,
            copied: 0,
            skipped: 0,
            failed: 0,
            problems: Vec::new(),
            error: None,
            seconds: 0,
        };
        let mut account = session.ctx.params.clone();
        account.password.clear();
        let job = Job {
            session: Mutex::new(Some(session)),
            account,
            plan: Mutex::new(plan),
            running: tokio::sync::Mutex::default(),
            listed: AtomicBool::new(false),
            signal: watch::Sender::new(Signal::Run),
            view: Mutex::new(view),
        };
        self.jobs.lock().unwrap().insert(id, Arc::new(job));
        id
    }

    fn job(&self, id: u64) -> Result<Arc<Job>> {
        let job = self.jobs.lock().unwrap().get(&id).cloned();
        job.ok_or_else(|| AppError::other("La transferencia ya no está disponible. Vuelve a intentarlo."))
    }

    pub async fn start(&self, id: u64, on_conflict: OnConflict) -> Result<()> {
        let job = self.job(id)?;
        job.plan.lock().unwrap().resolve(on_conflict);
        job.listed.store(true, Ordering::Relaxed);
        self.launch(job);
        Ok(())
    }

    /// Continúa un trabajo pausado o reintenta lo que falló. `current` es una conexión abierta con
    /// la misma cuenta y su pestaña; sin ella sigue con la que tuviera.
    pub async fn resume(&self, id: u64, current: Option<(u64, Arc<Session>)>) -> Result<()> {
        let job = self.job(id)?;
        if let Some((tab, session)) = current {
            job.view.lock().unwrap().tab = tab;
            *job.session.lock().unwrap() = Some(session);
        }
        {
            let mut view = job.view.lock().unwrap();
            let resumable = matches!(view.state, State::Paused | State::Failed)
                || (view.state == State::Done && view.failed > 0);
            if !resumable {
                return Ok(());
            }
            view.state = State::Waiting;
        }
        // Tras una pausa puede seguir cerrándose.
        drop(job.running.lock().await);
        job.plan.lock().unwrap().retry();
        job.signal.send_replace(Signal::Run);
        self.launch(job);
        Ok(())
    }

    pub fn pause(&self, id: u64) {
        if let Ok(job) = self.job(id) {
            job.stop(Signal::Pause);
        }
    }

    /// `current`, como en `resume`, sirve para limpiar lo que haya quedado en el servidor.
    pub fn cancel(&self, id: u64, current: Option<Arc<Session>>) {
        let Ok(job) = self.job(id) else { return };
        {
            let mut session = job.session.lock().unwrap();
            if session.is_none() {
                *session = current;
            }
        }
        let state = job.view.lock().unwrap().state;
        match state {
            State::Waiting | State::Running => job.stop(Signal::Cancel),
            // Se ejecuta otra vez solo para limpiar lo que quedó a medias.
            State::Paused | State::Failed => {
                job.view.lock().unwrap().state = State::Waiting;
                job.signal.send_replace(Signal::Cancel);
                self.launch(job);
            }
            State::Done | State::Cancelled => {}
        }
    }

    /// Descarta un trabajo que no llegó a empezar o quita de la lista uno terminado.
    pub fn remove(&self, id: u64) {
        self.jobs.lock().unwrap().remove(&id);
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Pausa todo lo que use una sesión que se va a cerrar.
    pub fn pause_session(&self, session: &Arc<Session>) {
        for job in self.jobs.lock().unwrap().values() {
            if job.session.lock().unwrap().as_ref().is_some_and(|s| Arc::ptr_eq(s, session)) {
                job.stop(Signal::Pause);
            }
        }
    }

    fn launch(&self, job: Arc<Job>) {
        let (marks, emit, finished) = (self.marks.clone(), self.emit.clone(), self.finished.clone());
        let Some(session) = job.session.lock().unwrap().clone() else {
            // Solo se llega aquí al cancelar algo de otro día sin conexión con su servidor.
            let problems = transfer::abandon(&marks, &job.plan, &job.account.server_key());
            let view = job.update(|v| (v.state, v.error, v.problems) = (State::Cancelled, None, problems));
            if let Some(finished) = finished.get() {
                finished(&view, Duration::ZERO, job.plan.lock().unwrap().copied(NAMED));
            }
            emit(view);
            return;
        };
        emit(job.update(|v| {
            v.state = State::Waiting;
            v.error = None;
            v.problems.clear();
        }));
        tokio::spawn(async move {
            let running = job.running.lock().await;
            let start = Instant::now();
            let report = |snapshot: Snapshot| {
                emit(job.update(|v| {
                    v.state = State::Running;
                    v.progress = Some(snapshot);
                }))
            };
            let outcome =
                transfer::run(&session, &marks, &job.plan, job.signal.subscribe(), &report).await;
            drop(running);
            session.release().await;
            let took = start.elapsed();
            let view = job.update(|v| {
                v.seconds += took.as_secs();
                v.copied = outcome.copied;
                v.skipped = outcome.skipped;
                v.failed = outcome.failed;
                v.problems = outcome.problems;
                (v.state, v.error) = match outcome.end {
                    End::Done => (State::Done, None),
                    End::Paused => (State::Paused, None),
                    End::Cancelled => (State::Cancelled, None),
                    End::Stopped(reason) => (State::Failed, Some(reason)),
                };
            });
            if let Some(finished) = finished.get().filter(|_| view.state != State::Paused) {
                finished(&view, took, job.plan.lock().unwrap().copied(NAMED));
            }
            emit(view);
        });
    }
}

impl Job {
    /// Los que están en marcha se guardan en pausa.
    fn to_save(&self) -> Option<Saved> {
        if !self.listed.load(Ordering::Relaxed) || *self.signal.borrow() == Signal::Cancel {
            return None;
        }
        let mut view = self.view.lock().unwrap().clone();
        view.state = match view.state {
            State::Waiting | State::Running | State::Paused => State::Paused,
            state => state,
        };
        if let Some(progress) = &mut view.progress {
            (progress.speed, progress.notice) = (None, None);
        }
        let plan = self.plan.lock().unwrap().to_keep()?;
        Some(Saved { account: self.account.clone(), view, plan })
    }

    fn update(&self, change: impl FnOnce(&mut JobView)) -> JobView {
        let mut view = self.view.lock().unwrap();
        change(&mut view);
        view.clone()
    }

    fn stop(&self, signal: Signal) {
        // Una cancelación no se rebaja a pausa.
        self.signal.send_if_modified(|current| {
            let change = *current != signal && *current != Signal::Cancel;
            if change {
                *current = signal;
            }
            change
        });
    }
}
