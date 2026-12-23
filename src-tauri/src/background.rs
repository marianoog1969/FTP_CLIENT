//! Sincronizaciones programadas con el programa cerrado. Windows abre `cliente-ftp.exe --programadas` a
//! su hora (véase windows_task.rs): sin ventana, hace las que tocan y se cierra.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use futures_util::{stream::FuturesUnordered, StreamExt};

use crate::{
    history::History,
    limits::Limits,
    marks::Marks,
    notify,
    queue::{JobView, Queue, State},
    schedule::{Schedule, Task, Turn},
    settings::SettingsStore,
    sites::Sites,
    tasks::{describe, perform, Means, LOOK_EVERY},
    trust::TrustStore,
};

pub const FLAG: &str = "--programadas";

/// Si la ventana está abierta las hace ella. Se espera más de lo que tarda en mirar, por si se estaba
/// cerrando justo a la hora.
const TURN_TRIES: u32 = 6;
const TURN_PAUSE: Duration = Duration::from_secs(5);
/// No se cierra si falta menos que esto para la siguiente: Windows no abre el programa dos veces a la vez.
const AHEAD: Duration = Duration::from_secs(90);

pub fn run() {
    let Some(data) = dirs::data_local_dir().map(|d| d.join(crate::APP_ID)) else { return };
    let Ok(runtime) = tokio::runtime::Runtime::new() else { return };
    let failures = runtime.block_on(async {
        let turn = Turn::new(&data);
        for _ in 0..TURN_TRIES {
            if turn.take() {
                return work(&data).await;
            }
            tokio::time::sleep(TURN_PAUSE).await;
        }
        Vec::new()
    });
    match &failures[..] {
        [] => {}
        [(name, problem)] => notify::show_alone("Sincronización programada con fallos", &format!("{name}: {problem}")),
        all => {
            let names: Vec<_> = all.iter().map(|(name, _)| name.as_str()).collect();
            notify::show_alone("Sincronizaciones programadas con fallos", &names.join(", "));
        }
    }
}

/// Hace las que tocan. Devuelve el nombre y el problema de las que han fallado y la vez anterior no: si
/// no, una que va cada pocos minutos avisaría sin parar.
pub async fn work(data: &Path) -> Vec<(String, String)> {
    let schedule = Schedule::open(data.join("programadas.json"));
    let settings = SettingsStore::open(data.join("ajustes.json"));
    if !settings.get().background {
        return Vec::new();
    }
    let limits = Arc::new(Limits::default());
    settings.get().apply(&limits);
    let sites = Sites::open(data.join("sitios.json"));
    sites.share(settings.get().shared_dir.as_deref());
    let sites = Arc::new(sites);
    let shared = sites.clone();
    // Si no se llega a la red vale la copia de la última vez.
    let _ = tokio::task::spawn_blocking(move || shared.refresh()).await;
    let trust = Arc::new(TrustStore::open(data.join("servidores-conocidos.json")));
    // Esta cola no se guarda: lo que quede sin copiar lo encuentra la siguiente comparación.
    let queue = Queue::open(PathBuf::new(), Arc::new(Marks::open(data.join("a-medias.json"))), Arc::new(|_| {}));
    let history = History::open(data.join("historial.jsonl"));
    queue.on_finish(Box::new(move |job, _, files| {
        let _ = history.add(job, files);
    }));
    let means = Means { trust: &trust, sites: &sites, settings: &settings, limits: &limits, queue: &queue };

    let mut failures = Vec::new();
    // Cada una se hace una sola vez, aunque no se pudiera guardar que ya está hecha.
    let mut done = HashSet::new();
    let mut running = FuturesUnordered::new();
    loop {
        for task in schedule.due() {
            if done.insert(task.id.clone()) && schedule.begin(&task.id) {
                running.push(async move {
                    let result = synchronize(means, &task).await;
                    (task, result)
                });
            }
        }
        if running.is_empty() && !schedule.soon(AHEAD, &done) {
            return failures;
        }
        tokio::select! {
            Some((task, result)) = running.next() => {
                let before = task.last.as_ref().is_none_or(|l| l.ok);
                if let Some(problem) = result.as_ref().err().filter(|_| before) {
                    failures.push((task.name.clone(), problem.clone()));
                }
                schedule.finish(&task.id, result);
            }
            _ = tokio::time::sleep(LOOK_EVERY) => {}
        }
    }
}

/// Compara, copia y espera a que acabe.
async fn synchronize(means: Means<'_>, task: &Task) -> Result<String, String> {
    let started = perform(means, task, Arc::new(|_| {})).await.map_err(|e| e.to_string())?;
    while started.jobs.iter().any(|id| means.queue.is_open(*id)) {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let jobs: Vec<JobView> = means.queue.list().into_iter().filter(|j| started.jobs.contains(&j.id)).collect();
    for id in &started.jobs {
        means.queue.remove(*id);
    }
    if let Some(job) = jobs.iter().find(|j| j.state == State::Failed) {
        return Err(job.error.clone().unwrap_or_else(|| "La copia se ha detenido.".into()));
    }
    let failed: usize = jobs.iter().map(|j| j.failed).sum();
    let problem = jobs.iter().find_map(|j| j.problems.first());
    if failed > 0 {
        let which = problem.map(|p| format!(" {p}")).unwrap_or_default();
        return Err(format!("No se han podido copiar {failed} de los {} cambios.{which}", started.changes));
    }
    if let Some(problem) = problem {
        return Err(problem.clone());
    }
    Ok(describe(started.changes, started.note, "hecho", "hechos"))
}
