//! Hace las sincronizaciones programadas y las órdenes de la interfaz para gestionarlas.

use std::{sync::Arc, time::Duration};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::{
    error::{AppError, Result},
    schedule::{self, Task, TaskView},
    session::Session,
    sync::{self, Mode},
    transfer::OnConflict,
    AppState,
};

const LOOK_EVERY: Duration = Duration::from_secs(20);

fn notify(app: &AppHandle) {
    let _ = app.emit("schedule", app.state::<AppState>().schedule.list());
}

/// Mira de vez en cuando si toca alguna, mientras el programa esté abierto.
pub async fn watch(app: AppHandle) {
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        for task in app.state::<AppState>().schedule.due() {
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
        let result = perform(&app, &task).await.map_err(|e| e.to_string());
        app.state::<AppState>().schedule.finish(&task.id, result);
        notify(&app);
    });
}

/// Compara y pone en la cola los cambios. Devuelve lo que ha encontrado.
async fn perform(app: &AppHandle, task: &Task) -> Result<String> {
    let state = app.state::<AppState>();
    let jobs = state.scheduled.lock().unwrap().get(&task.id).cloned().unwrap_or_default();
    if jobs.iter().any(|id| state.queue.is_open(*id)) {
        return Err(AppError::other("La vez anterior no ha terminado: revisa las transferencias."));
    }
    let params = state
        .sites
        .params(&task.site, None)?
        .ok_or_else(|| AppError::other("El sitio no tiene la contraseña guardada."))?;
    if params.read_only && task.mode != Mode::Download {
        return Err(AppError::read_only());
    }
    let session = Arc::new(Session::detached(state.context(app.clone(), 0, params)?));
    session.set_connections(state.settings.get().connections);
    let result = compare_and_queue(&state, task, &session).await;
    session.release().await;
    result
}

async fn compare_and_queue(state: &AppState, task: &Task, session: &Arc<Session>) -> Result<String> {
    let request = sync::Request {
        mode: task.mode,
        local_dir: task.local_dir.clone(),
        remote_dir: task.remote_dir.clone(),
    };
    let found = match sync::compare(session, &state.queue.marks, &request).await {
        Err(AppError::Untrusted { host, .. }) => {
            return Err(AppError::other(format!(
                "No se ha confirmado la identidad de {host}. Conéctate una vez a mano."
            )))
        }
        found => found?,
    };
    let (chosen, note) = schedule::choose(&found, task.delete_extra);
    let mut queued = Vec::new();
    for plan in sync::plans(&found, &chosen)? {
        let target = found.target(plan.direction);
        let id = state.queue.add(0, session.clone(), plan, task.name.clone(), target);
        queued.push(id);
        state.queue.start(id, OnConflict::Overwrite).await?;
    }
    state.scheduled.lock().unwrap().insert(task.id.clone(), queued);
    let changes = match chosen.len() {
        0 => "Sin cambios que copiar".to_owned(),
        1 => "1 cambio enviado a la cola".to_owned(),
        n => format!("{n} cambios enviados a la cola"),
    };
    Ok(match note {
        Some(note) => format!("{changes}. Aviso: {note}."),
        None => changes,
    })
}

#[tauri::command]
pub fn list_schedule(state: State<'_, AppState>) -> Vec<TaskView> {
    state.schedule.list()
}

#[tauri::command]
pub fn save_schedule(app: AppHandle, state: State<'_, AppState>, task: Task) -> Result<()> {
    if state.sites.get(&task.site).is_some_and(|s| s.read_only) && task.mode != Mode::Download {
        return Err(AppError::other("Ese sitio es de solo lectura: solo se puede bajar."));
    }
    state.schedule.save(task)?;
    notify(&app);
    Ok(())
}

#[tauri::command]
pub fn delete_schedule(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<()> {
    state.schedule.delete(&id)?;
    notify(&app);
    Ok(())
}

// Asíncrona porque arranca una tarea, y para eso hace falta estar en Tokio.
#[tauri::command]
pub async fn run_schedule(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<()> {
    let task = state.schedule.get(&id).ok_or_else(|| AppError::other("Esa tarea ya no existe."))?;
    launch(&app, task);
    Ok(())
}
