//! Cola de transferencias. Cada sesión copia un trabajo cada vez, por orden de llegada.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use serde::Serialize;
use tokio::sync::watch;

use crate::{
    error::{AppError, Result},
    marks::Marks,
    session::Session,
    transfer::{self, Direction, End, OnConflict, Plan, Signal, Snapshot},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, Serialize)]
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
}

struct Job {
    session: Mutex<Arc<Session>>,
    /// Bloqueado mientras se ejecuta.
    plan: tokio::sync::Mutex<Plan>,
    signal: watch::Sender<Signal>,
    view: Mutex<JobView>,
}

type Emit = Arc<dyn Fn(JobView) + Send + Sync>;

pub struct Queue {
    pub marks: Arc<Marks>,
    jobs: Mutex<BTreeMap<u64, Arc<Job>>>,
    next: AtomicU64,
    emit: Emit,
}

impl Queue {
    pub fn new(marks: Arc<Marks>, emit: Emit) -> Self {
        Self { marks, jobs: Mutex::default(), next: AtomicU64::new(1), emit }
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
        };
        let job = Job {
            session: Mutex::new(session),
            plan: tokio::sync::Mutex::new(plan),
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
        job.plan.lock().await.resolve(on_conflict);
        self.launch(job);
        Ok(())
    }

    /// Continúa un trabajo pausado o reintenta lo que falló. `current` es la conexión que la
    /// pestaña tenga ahora: si es de la misma cuenta, se aprovecha.
    pub async fn resume(&self, id: u64, current: Option<Arc<Session>>) -> Result<()> {
        let job = self.job(id)?;
        {
            let mut view = job.view.lock().unwrap();
            let resumable = matches!(view.state, State::Paused | State::Failed)
                || (view.state == State::Done && view.failed > 0);
            if !resumable {
                return Ok(());
            }
            view.state = State::Waiting;
        }
        if let Some(current) = current {
            let mut session = job.session.lock().unwrap();
            if current.ctx.server_key() == session.ctx.server_key() {
                *session = current;
            }
        }
        job.plan.lock().await.retry();
        job.signal.send_replace(Signal::Run);
        self.launch(job);
        Ok(())
    }

    pub fn pause(&self, id: u64) {
        if let Ok(job) = self.job(id) {
            job.stop(Signal::Pause);
        }
    }

    pub fn cancel(&self, id: u64) {
        let Ok(job) = self.job(id) else { return };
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
    }

    /// Pausa todo lo que use una sesión que se va a cerrar.
    pub fn pause_session(&self, session: &Arc<Session>) {
        for job in self.jobs.lock().unwrap().values() {
            if Arc::ptr_eq(&job.session.lock().unwrap(), session) {
                job.stop(Signal::Pause);
            }
        }
    }

    fn launch(&self, job: Arc<Job>) {
        let (marks, emit) = (self.marks.clone(), self.emit.clone());
        emit(job.update(|v| {
            v.state = State::Waiting;
            v.error = None;
            v.problems.clear();
        }));
        tokio::spawn(async move {
            let mut plan = job.plan.lock().await;
            let session = job.session.lock().unwrap().clone();
            let report = |snapshot: Snapshot| {
                emit(job.update(|v| {
                    v.state = State::Running;
                    v.progress = Some(snapshot);
                }))
            };
            let outcome =
                transfer::run(&session, &marks, &mut plan, job.signal.subscribe(), &report).await;
            drop(plan);
            session.release().await;
            emit(job.update(|v| {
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
            }));
        });
    }
}

impl Job {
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
