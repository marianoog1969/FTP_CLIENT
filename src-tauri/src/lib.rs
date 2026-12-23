pub mod engine;
pub mod error;
pub mod local;
pub mod session;
pub mod transfer;
pub mod trust;
#[cfg(all(windows, target_env = "gnu"))]
mod webview_loader;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio_util::sync::CancellationToken;

use engine::{ConnectParams, Context, Entry};
use error::{AppError, Result};
use session::Session;
use transfer::{Direction, OnConflict, Outcome, Plan, PlanSummary, Request, Snapshot};
use trust::TrustStore;

#[cfg(all(windows, target_env = "gnu"))]
const APP_ID: &str = "es.clienteftp.app";

struct AppState {
    trust: Arc<TrustStore>,
    session: Mutex<Option<Arc<Session>>>,
    next_id: AtomicU64,
    plans: Mutex<HashMap<u64, (Arc<Session>, Direction, Plan)>>,
    running: Mutex<HashMap<u64, CancellationToken>>,
}

impl AppState {
    fn session(&self) -> Result<Arc<Session>> {
        self.session
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| AppError::other("No hay ninguna conexión abierta."))
    }

    async fn end_session(&self) {
        for token in self.running.lock().unwrap().values() {
            token.cancel();
        }
        self.plans.lock().unwrap().clear();
        let old = self.session.lock().unwrap().take();
        if let Some(session) = old {
            session.close().await;
        }
    }
}

#[derive(Serialize)]
struct Listing {
    path: String,
    entries: Vec<Entry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalStart {
    drives: Vec<String>,
    path: String,
}

#[derive(Serialize)]
struct Prepared {
    id: u64,
    #[serde(flatten)]
    summary: PlanSummary,
}

#[derive(Clone, Serialize)]
struct TransferProgress {
    id: u64,
    #[serde(flatten)]
    snapshot: Snapshot,
}

/// Conecta y devuelve la carpeta inicial. `accept` es la huella que el usuario acaba de confirmar.
#[tauri::command]
async fn connect(
    app: AppHandle,
    state: State<'_, AppState>,
    params: ConnectParams,
    accept: Option<String>,
) -> Result<Listing> {
    state.end_session().await;
    let log = Arc::new(move |line: String| {
        let _ = app.emit("log", line);
    });
    let ctx = Context::new(params, state.trust.clone(), log);
    if let Some(fingerprint) = accept {
        state.trust.accept(&ctx.trust_key(), &fingerprint)?;
    }
    let (session, path, entries) = Session::open(ctx).await?;
    *state.session.lock().unwrap() = Some(Arc::new(session));
    Ok(Listing { path, entries })
}

#[tauri::command]
async fn disconnect(state: State<'_, AppState>) -> Result<()> {
    state.end_session().await;
    Ok(())
}

#[tauri::command]
async fn list_remote(state: State<'_, AppState>, path: String) -> Result<Listing> {
    let (path, entries) = state.session()?.list(&path).await?;
    Ok(Listing { path, entries })
}

#[tauri::command]
async fn make_remote_dir(state: State<'_, AppState>, dir: String, name: String) -> Result<()> {
    check_name(&name)?;
    state.session()?.mkdir(&engine::join(&dir, &name)).await
}

#[tauri::command]
async fn make_local_dir(dir: PathBuf, name: String) -> Result<()> {
    check_name(&name)?;
    if local::safe_name(&name) != name {
        return Err(AppError::other("Windows no admite ese nombre de carpeta."));
    }
    let path = dir.join(name);
    std::fs::create_dir(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => AppError::other("Ya existe una carpeta con ese nombre."),
        _ => error::local_error(&path, e),
    })
}

fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || matches!(name, "." | "..") || name.contains(['/', '\r', '\n', '\0']) {
        return Err(AppError::other("Ese nombre de carpeta no es válido."));
    }
    Ok(())
}

#[tauri::command]
fn local_start(app: AppHandle) -> LocalStart {
    let drives = local::drives();
    let path = app
        .path()
        .home_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| drives.first().cloned().unwrap_or_default());
    LocalStart { drives, path }
}

/// Lista `path`, o la carpeta que la contiene si `parent` es cierto.
#[tauri::command]
async fn list_local(path: PathBuf, parent: bool) -> Result<Listing> {
    // «C:» a secas es la carpeta actual de la unidad, no su raíz.
    let mut path = if path.as_os_str().to_string_lossy().ends_with(':') {
        PathBuf::from(format!("{}\\", path.display()))
    } else {
        path
    };
    if !path.is_absolute() {
        return Err(AppError::other("Escribe la ruta completa, por ejemplo C:\\Users."));
    }
    if parent {
        path = path.parent().map(Path::to_path_buf).unwrap_or(path);
    }
    let shown = path.to_string_lossy().into_owned();
    let entries = tauri::async_runtime::spawn_blocking(move || local::list(&path))
        .await
        .map_err(|e| AppError::other(e.to_string()))??;
    Ok(Listing { path: shown, entries })
}

/// Separa las rutas soltadas desde el Explorador en carpeta y nombre.
#[tauri::command]
fn split_paths(paths: Vec<PathBuf>) -> Vec<(String, String)> {
    paths
        .iter()
        .filter_map(|p| Some((p.parent()?.to_str()?.to_owned(), p.file_name()?.to_str()?.to_owned())))
        .collect()
}

#[tauri::command]
async fn prepare_transfer(state: State<'_, AppState>, request: Request) -> Result<Prepared> {
    let session = state.session()?;
    let plan = transfer::plan(&session, &request).await?;
    let summary = plan.summary();
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    state.plans.lock().unwrap().insert(id, (session, request.direction, plan));
    Ok(Prepared { id, summary })
}

#[tauri::command]
async fn run_transfer(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u64,
    on_conflict: OnConflict,
) -> Result<Outcome> {
    let (session, direction, plan) = state
        .plans
        .lock()
        .unwrap()
        .remove(&id)
        .ok_or_else(|| AppError::other("La transferencia ya no está disponible. Vuelve a intentarlo."))?;
    let cancel = CancellationToken::new();
    state.running.lock().unwrap().insert(id, cancel.clone());
    let report = move |snapshot| {
        let _ = app.emit("transfer", TransferProgress { id, snapshot });
    };
    let outcome = transfer::run(&session, direction, plan, on_conflict, &cancel, &report).await;
    state.running.lock().unwrap().remove(&id);
    Ok(outcome)
}

/// Cancela una transferencia en curso, en espera o solo preparada.
#[tauri::command]
fn cancel_transfer(state: State<'_, AppState>, id: u64) {
    state.plans.lock().unwrap().remove(&id);
    if let Some(token) = state.running.lock().unwrap().get(&id) {
        token.cancel();
    }
}

pub fn run() {
    #[cfg(windows)]
    if tauri::webview_version().is_err() {
        missing_webview();
        return;
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data = app.path().app_local_data_dir()?;
            app.manage(AppState {
                trust: Arc::new(TrustStore::open(data.join("servidores-conocidos.json"))),
                session: Mutex::default(),
                next_id: AtomicU64::new(1),
                plans: Mutex::default(),
                running: Mutex::default(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            connect,
            disconnect,
            list_remote,
            make_remote_dir,
            make_local_dir,
            local_start,
            list_local,
            split_paths,
            prepare_transfer,
            run_transfer,
            cancel_transfer,
        ])
        .run(tauri::generate_context!())
        .expect("no se ha podido iniciar la ventana");
}

#[cfg(windows)]
fn missing_webview() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let text = wide(
        "Falta Microsoft Edge WebView2, que Windows 11 trae de serie.\n\n\
         Descárgalo de la web de Microsoft (busca «WebView2 Runtime»), instálalo y vuelve a abrir el programa.",
    );
    let title = wide("Cliente FTP");
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONWARNING) };
}
