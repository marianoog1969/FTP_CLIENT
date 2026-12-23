//! Hace las sincronizaciones programadas y las órdenes de la interfaz para gestionarlas.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{
    engine::{ConnectParams, Context, Log},
    error::{AppError, Result},
    limits::Limits,
    queue::Queue,
    schedule::{self, Task, TaskView},
    session::Session,
    settings::SettingsStore,
    sites::Sites,
    sync::{self, Mode},
    transfer::OnConflict,
    trust::TrustStore,
    log_to, windows_task, AppState,
};

pub const LOOK_EVERY: Duration = Duration::from_secs(20);

/// Lo que hace falta para sincronizar, con ventana o sin ella.
#[derive(Clone, Copy)]
pub struct Means<'a> {
    pub trust: &'a Arc<TrustStore>,
    pub sites: &'a Sites,
    pub settings: &'a SettingsStore,
    pub limits: &'a Arc<Limits>,
    pub queue: &'a Queue,
}

impl Means<'_> {
    pub fn context(&self, params: ConnectParams, log: Log) -> Result<Context> {
        let mut ctx = Context::new(params, self.trust.clone(), log);
        ctx.limits = self.limits.clone();
        if !ctx.params.direct {
            ctx.proxy = self.settings.get().proxy()?;
        }
        Ok(ctx)
    }
}

/// Lo que ha encontrado una sincronización y los trabajos que ha puesto en la cola.
pub struct Started {
    pub changes: usize,
    pub note: Option<String>,
    pub jobs: Vec<u64>,
}

/// Compara y pone en la cola los cambios.
pub async fn perform(means: Means<'_>, task: &Task, log: Log) -> Result<Started> {
    let params = means
        .sites
        .params(&task.site, None)?
        .ok_or_else(|| AppError::other("El sitio no tiene la contraseña guardada."))?;
    if params.read_only && task.mode != Mode::Download {
        return Err(AppError::read_only());
    }
    let session = Arc::new(Session::detached(means.context(params, log)?));
    session.set_connections(means.settings.get().connections);
    let result = compare_and_queue(means.queue, task, &session).await;
    session.release().await;
    result
}

async fn compare_and_queue(queue: &Queue, task: &Task, session: &Arc<Session>) -> Result<Started> {
    let request = sync::Request {
        mode: task.mode,
        local_dir: task.local_dir.clone(),
        remote_dir: task.remote_dir.clone(),
    };
    let found = match sync::compare(session, &queue.marks, &request).await {
        Err(AppError::Untrusted { host, .. }) => {
            return Err(AppError::other(format!(
                "No se ha confirmado la identidad de {host}. Conéctate una vez a mano."
            )))
        }
        found => found?,
    };
    let (chosen, note) = schedule::choose(&found, task.delete_extra);
    let mut jobs = Vec::new();
    for plan in sync::plans(&found, &chosen)? {
        let target = found.target(plan.direction);
        let id = queue.add(0, session.clone(), plan, task.name.clone(), target);
        jobs.push(id);
        queue.start(id, OnConflict::Overwrite).await?;
    }
    Ok(Started { changes: chosen.len(), note, jobs })
}

/// `one` y `many` dicen qué se ha hecho con los cambios.
pub fn describe(changes: usize, note: Option<String>, one: &str, many: &str) -> String {
    let text = match changes {
        0 => "Sin cambios que copiar".to_owned(),
        1 => format!("1 cambio {one}"),
        n => format!("{n} cambios {many}"),
    };
    match note {
        Some(note) => format!("{text}. Aviso: {note}."),
        None => text,
    }
}

/// Lo que enseña la ventana de sincronizaciones programadas.
#[derive(Clone, Serialize)]
pub struct Overview {
    tasks: Vec<TaskView>,
    /// Se hacen también con el programa cerrado.
    background: bool,
    /// Por qué Windows no las va a hacer con el programa cerrado.
    problem: Option<String>,
    /// Las está haciendo otra copia del programa.
    elsewhere: bool,
}

fn overview(state: &AppState) -> Overview {
    Overview {
        tasks: state.schedule.list(),
        background: state.settings.get().background,
        problem: state.background_problem.lock().unwrap().clone(),
        elsewhere: !state.turn.take(),
    }
}

fn notify(app: &AppHandle) {
    let _ = app.emit("schedule", overview(&app.state::<AppState>()));
}

/// Deja en Windows el encargo que corresponde a las tareas que hay. Al abrir el programa también hace
/// falta, por si se ha movido de carpeta.
pub async fn register(app: &AppHandle) {
    // De uno en uno, para que el último en llegar deje lo último.
    static ORDER: Mutex<()> = Mutex::new(());
    let handle = app.clone();
    let work = move || {
        let _order = ORDER.lock().unwrap();
        let state = handle.state::<AppState>();
        let tasks = if state.settings.get().background { state.schedule.all() } else { Vec::new() };
        *state.background_problem.lock().unwrap() = windows_task::update(&tasks).err().map(|e| e.to_string());
    };
    let _ = tauri::async_runtime::spawn_blocking(work).await;
    notify(app);
}

/// Mira de vez en cuando si toca alguna, mientras la ventana esté abierta.
pub async fn watch(app: AppHandle) {
    register(&app).await;
    let mut had_turn = app.state::<AppState>().turn.take();
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        let state = app.state::<AppState>();
        if !state.turn.take() {
            continue;
        }
        if !had_turn {
            // Quien las hacía sin ventana ha terminado.
            had_turn = true;
            notify(&app);
        }
        for task in state.schedule.due() {
            launch(&app, task);
        }
    }
}

fn launch(app: &AppHandle, task: Task) {
    if !app.state::<AppState>().schedule.begin(&task.id) {
        return;
    }
    notify(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = send_to_queue(&app, &task).await.map_err(|e| e.to_string());
        app.state::<AppState>().schedule.finish(&task.id, result);
        notify(&app);
    });
}

async fn send_to_queue(app: &AppHandle, task: &Task) -> Result<String> {
    let state = app.state::<AppState>();
    let jobs = state.scheduled.lock().unwrap().get(&task.id).cloned().unwrap_or_default();
    if jobs.iter().any(|id| state.queue.is_open(*id)) {
        return Err(AppError::other("La vez anterior no ha terminado: revisa las transferencias."));
    }
    let started = perform(state.means(), task, log_to(app.clone(), 0)).await?;
    state.scheduled.lock().unwrap().insert(task.id.clone(), started.jobs);
    Ok(describe(started.changes, started.note, "enviado a la cola", "enviados a la cola"))
}

#[tauri::command]
pub fn list_schedule(state: State<'_, AppState>) -> Overview {
    overview(&state)
}

#[tauri::command]
pub async fn save_schedule(app: AppHandle, state: State<'_, AppState>, task: Task) -> Result<()> {
    if state.sites.get(&task.site).is_some_and(|s| s.read_only) && task.mode != Mode::Download {
        return Err(AppError::other("Ese sitio es de solo lectura: solo se puede bajar."));
    }
    state.schedule.save(task)?;
    register(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn delete_schedule(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<()> {
    state.schedule.delete(&id)?;
    register(&app).await;
    Ok(())
}

/// Elige si se hacen también con el programa cerrado.
#[tauri::command]
pub async fn set_background(app: AppHandle, state: State<'_, AppState>, on: bool) -> Result<()> {
    let mut settings = state.settings.get();
    settings.background = on;
    state.settings.set(settings, None)?;
    register(&app).await;
    Ok(())
}

// Asíncrona porque arranca una tarea, y para eso hace falta estar en Tokio.
#[tauri::command]
pub async fn run_schedule(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<()> {
    let task = state.schedule.get(&id).ok_or_else(|| AppError::other("Esa tarea ya no existe."))?;
    if !state.turn.take() {
        return Err(AppError::other(
            "Otra copia del programa está haciendo las sincronizaciones. Espera a que termine.",
        ));
    }
    launch(&app, task);
    Ok(())
}
