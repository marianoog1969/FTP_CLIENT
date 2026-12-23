//! Órdenes de la interfaz que no son conectar ni transferir: buscar, medir, ver, comprimir, permisos,
//! historial y demás.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio_util::sync::CancellationToken;

use crate::{
    access::{self, Access},
    archive, check_name,
    error::{AppError, Result},
    explore::{self, Found, Pattern, Place, SearchEnd, Side, Size},
    explorer::{self, Spot},
    favorites::Folders,
    history::Record,
    icons::{self, FileType},
    preview::{self, Preview},
    update, AppState,
};

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| AppError::other(e.to_string()))
}

fn check_local(dir: &Path, names: &[String]) -> Result<()> {
    if !dir.is_absolute() || names.is_empty() {
        return Err(AppError::other("Esa carpeta no es válida."));
    }
    names.iter().try_for_each(|n| check_name(n))
}

impl AppState {
    fn place(&self, tab: u64, side: Side) -> Result<Place> {
        Ok(match side {
            Side::Local => Place::Local,
            Side::Remote => Place::Remote(self.session(tab)?),
        })
    }

    /// Aviso para cortar un recorrido desde la interfaz, que elige el número.
    fn begin(&self, task: u64) -> CancellationToken {
        let token = CancellationToken::new();
        self.tasks.lock().unwrap().insert(task, token.clone());
        token
    }

    fn end(&self, task: u64) {
        self.tasks.lock().unwrap().remove(&task);
    }
}

#[derive(Clone, Serialize)]
struct Event<T> {
    task: u64,
    #[serde(flatten)]
    news: T,
}

#[tauri::command]
pub async fn search_files(
    app: AppHandle,
    state: State<'_, AppState>,
    task: u64,
    tab: u64,
    side: Side,
    dir: String,
    text: String,
) -> Result<SearchEnd> {
    if text.trim().is_empty() {
        return Err(AppError::other("Escribe qué quieres buscar."));
    }
    let place = state.place(tab, side)?;
    let cancel = state.begin(task);
    let report = move |news: Found| drop(app.emit("found", Event { task, news }));
    let result = explore::search(&place, &dir, &Pattern::new(&text), &cancel, &report).await;
    state.end(task);
    result
}

#[tauri::command]
pub async fn measure_files(
    app: AppHandle,
    state: State<'_, AppState>,
    task: u64,
    tab: u64,
    side: Side,
    dir: String,
    names: Vec<String>,
) -> Result<Size> {
    let place = state.place(tab, side)?;
    let cancel = state.begin(task);
    let report = move |news: Size| drop(app.emit("measured", Event { task, news }));
    let result = explore::measure(&place, &dir, &names, &cancel, &report).await;
    state.end(task);
    result
}

#[tauri::command]
pub fn cancel_task(state: State<'_, AppState>, task: u64) {
    if let Some(token) = state.tasks.lock().unwrap().remove(&task) {
        token.cancel();
    }
}

#[tauri::command]
pub async fn preview_file(
    state: State<'_, AppState>,
    tab: u64,
    side: Side,
    dir: String,
    name: String,
) -> Result<Preview> {
    check_name(&name)?;
    match side {
        Side::Local => blocking(move || preview::local(&Path::new(&dir).join(&name), &name)).await?,
        Side::Remote => {
            let session = state.session(tab)?;
            preview::remote(&session, &dir, &name, &std::env::temp_dir().join("ClienteFTP")).await
        }
    }
}

/// Devuelve el nombre del ZIP.
#[tauri::command]
pub async fn compress_files(dir: PathBuf, names: Vec<String>, name: String) -> Result<String> {
    check_local(&dir, &names)?;
    crate::check_local_name(&name)?;
    blocking(move || archive::compress(&dir, &names, &name)).await?
}

/// Devuelve el nombre de la carpeta que crea.
#[tauri::command]
pub async fn extract_file(dir: PathBuf, name: String) -> Result<String> {
    check_local(&dir, std::slice::from_ref(&name))?;
    blocking(move || archive::extract(&dir.join(name))).await?
}

/// Lo que puede hacer con cada archivo quien usa el programa. Solo se pide para los que se ven.
#[tauri::command]
pub async fn local_permissions(dir: PathBuf, names: Vec<String>) -> Result<Vec<Option<&'static str>>> {
    check_local(&dir, &names)?;
    blocking(move || names.iter().map(|n| access::summary(&dir.join(n))).collect()).await
}

#[tauri::command]
pub async fn local_access(dir: PathBuf, name: String) -> Result<Access> {
    check_local(&dir, std::slice::from_ref(&name))?;
    blocking(move || access::details(&dir.join(name))).await?
}

/// Icono y nombre de cada extensión. Sin extensión, `None` es una carpeta.
#[tauri::command]
pub async fn file_types(extensions: Vec<Option<String>>) -> Result<Vec<FileType>> {
    let valid = |e: &Option<String>| {
        e.as_deref().is_none_or(|e| e.len() <= 40 && !e.contains(['\\', '/', ':', '.', '\0']))
    };
    blocking(move || {
        extensions
            .iter()
            .map(|e| if valid(e) { icons::file_type(e.as_deref()) } else { FileType::default() })
            .collect()
    })
    .await
}

/// Carpeta del Explorador sobre la que se acaba de soltar algo. `None` si se ha soltado aquí mismo.
#[tauri::command]
pub async fn drop_folder(app: AppHandle) -> Result<Option<PathBuf>> {
    match explorer::under_pointer(app.path().desktop_dir().ok()).await {
        Spot::Folder(path) => Ok(Some(path)),
        Spot::Own => Ok(None),
        Spot::Elsewhere => Err(AppError::other(
            "Ahí no se puede soltar. Suéltalo en el escritorio o en una carpeta abierta en el Explorador.",
        )),
    }
}

#[tauri::command]
pub fn get_favorites(state: State<'_, AppState>, site: String) -> Folders {
    state.favorites.get(&site)
}

#[tauri::command]
pub fn set_favorites(state: State<'_, AppState>, site: String, folders: Folders) -> Result<()> {
    state.favorites.set(&site, folders)
}

#[tauri::command]
pub async fn list_history(state: State<'_, AppState>) -> Result<Vec<Record>> {
    let history = state.history.clone();
    blocking(move || history.list()).await
}

#[tauri::command]
pub async fn clear_history(state: State<'_, AppState>) -> Result<()> {
    state.history.clear()
}

#[tauri::command]
pub async fn export_history(state: State<'_, AppState>, path: PathBuf) -> Result<usize> {
    let history = state.history.clone();
    blocking(move || history.export(&path)).await?
}

#[derive(Clone, Serialize)]
struct Downloaded {
    done: u64,
    total: u64,
}

/// Baja e instala la última versión. Empieza a usarse con `restart`.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<()> {
    let version = app.package_info().version.to_string();
    let last = std::sync::Mutex::new(std::time::Instant::now());
    let progress = move |done, total| {
        let mut last = last.lock().unwrap();
        if done == total || last.elapsed().as_millis() > 150 {
            *last = std::time::Instant::now();
            let _ = app.emit("update", Downloaded { done, total });
        }
    };
    blocking(move || update::install(&version, &progress)).await?
}

#[tauri::command]
pub fn restart(app: AppHandle, state: State<'_, AppState>) -> Result<()> {
    // El programa nuevo lee la cola nada más abrirse.
    state.queue.save()?;
    update::relaunch()?;
    app.exit(0);
    Ok(())
}
