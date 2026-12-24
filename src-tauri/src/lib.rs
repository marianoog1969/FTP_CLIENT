pub mod access;
pub mod archive;
pub mod background;
pub mod edit;
pub mod engine;
pub mod error;
pub mod explore;
pub mod explorer;
pub mod favorites;
pub mod filezilla;
pub mod history;
pub mod icons;
pub mod limits;
pub mod local;
pub mod marks;
mod notify;
pub mod ops;
pub mod preview;
pub mod queue;
pub mod schedule;
mod secrets;
pub mod session;
pub mod settings;
pub mod sites;
mod store;
pub mod sync;
mod tasks;
mod tools;
pub mod transfer;
pub mod trust;
pub mod update;
pub mod vault;
pub mod windows_task;
#[cfg(all(windows, target_env = "gnu"))]
mod webview_loader;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio_util::sync::CancellationToken;

use edit::{EditView, Edits, Uploaded};
use engine::{ConnectParams, Context, Entry};
use error::{AppError, Result};
use favorites::Favorites;
use history::History;
use limits::Limits;
use local::{Folder, FolderKind};
use marks::Marks;
use ops::{Report, Scope};
use queue::{JobView, Queue, State as JobState};
use schedule::{Schedule, Turn};
use session::Session;
use settings::{Settings, SettingsStore};
use sites::{Imported, Site, Sites};
use sync::Comparison;
use tasks::Means;
use transfer::{Direction, OnConflict, PlanSummary, Request};
use trust::TrustStore;

/// El mismo que en tauri.conf.json: da nombre a la carpeta de datos.
const APP_ID: &str = "es.clienteftp.app";
const WEBSITE: &str = "https://github.com/marianoog1969/FTP_CLIENT";

struct AppState {
    trust: Arc<TrustStore>,
    sites: Sites,
    /// Una sesión por pestaña.
    sessions: Mutex<HashMap<u64, Arc<Session>>>,
    /// Sesiones abiertas solo para continuar transferencias, por cuenta.
    detached: Mutex<HashMap<String, Weak<Session>>>,
    queue: Arc<Queue>,
    settings: SettingsStore,
    limits: Arc<Limits>,
    edits: Arc<Edits>,
    /// Última comparación de carpetas de cada pestaña.
    comparisons: Mutex<HashMap<u64, (Arc<Session>, Comparison)>>,
    comparing: Mutex<HashMap<u64, CancellationToken>>,
    /// Búsquedas y medidas en marcha.
    tasks: Mutex<HashMap<u64, CancellationToken>>,
    favorites: Favorites,
    history: Arc<History>,
    schedule: Schedule,
    turn: Turn,
    /// Por qué Windows no va a hacer las sincronizaciones con el programa cerrado.
    background_problem: Mutex<Option<String>>,
    /// Trabajos de la última vez de cada sincronización programada.
    scheduled: Mutex<HashMap<String, Vec<u64>>>,
}

impl AppState {
    fn session(&self, tab: u64) -> Result<Arc<Session>> {
        let session = self.sessions.lock().unwrap().get(&tab).cloned();
        session.ok_or_else(|| AppError::other("No hay ninguna conexión abierta."))
    }

    fn context(&self, app: AppHandle, tab: u64, params: ConnectParams) -> Result<Context> {
        self.means().context(params, log_to(app, tab))
    }

    fn means(&self) -> Means<'_> {
        Means {
            trust: &self.trust,
            sites: &self.sites,
            settings: &self.settings,
            limits: &self.limits,
            queue: &self.queue,
        }
    }

    /// Conexión con la que seguir un trabajo: la de su pestaña, la de otra con la misma cuenta o
    /// una nueva con la contraseña de un sitio. `None` si el trabajo ya tiene la suya.
    fn session_for(&self, app: AppHandle, tab: u64, job: u64) -> Result<Option<(u64, Arc<Session>)>> {
        let (account, has_session) = self.queue.account(job)?;
        let key = account.server_key();
        {
            let sessions = self.sessions.lock().unwrap();
            let same = |s: &&Arc<Session>| {
                s.ctx.server_key() == key && s.ctx.params.read_only == account.read_only
            };
            let own = sessions.get(&tab).filter(same).map(|s| (tab, s.clone()));
            let other = || sessions.iter().find(|(_, s)| same(s)).map(|(tab, s)| (*tab, s.clone()));
            if let Some(found) = own.or_else(other) {
                return Ok(Some(found));
            }
        }
        if has_session {
            return Ok(None);
        }
        let mut detached = self.detached.lock().unwrap();
        if let Some(session) = detached.get(&key).and_then(Weak::upgrade) {
            return Ok(Some((0, session)));
        }
        let params = self.sites.account(&key).ok_or_else(|| {
            AppError::other(format!(
                "Conéctate a {} con el usuario {} y pulsa Reanudar otra vez.",
                account.host, account.user
            ))
        })?;
        let session = Arc::new(Session::detached(self.context(app, 0, params)?));
        session.set_connections(self.settings.get().connections);
        detached.insert(key, Arc::downgrade(&session));
        Ok(Some((0, session)))
    }

    /// Las transferencias a medias se pausan: conservan sus datos y se pueden reanudar.
    async fn end_session(&self, tab: u64) {
        if let Some(token) = self.comparing.lock().unwrap().remove(&tab) {
            token.cancel();
        }
        self.comparisons.lock().unwrap().remove(&tab);
        let old = self.sessions.lock().unwrap().remove(&tab);
        if let Some(session) = old {
            self.queue.pause_session(&session);
            session.close().await;
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Listing {
    path: String,
    entries: Vec<Entry>,
    /// Se puede fiar de las fechas para comparar.
    exact_times: bool,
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
struct LogLine {
    tab: u64,
    line: String,
}

/// La conexión de una pestaña se ha perdido o se ha recuperado.
#[derive(Clone, Serialize)]
struct Link {
    tab: u64,
    up: bool,
}

/// Registro que se ve en una pestaña.
fn log_to(app: AppHandle, tab: u64) -> engine::Log {
    Arc::new(move |line: String| {
        let _ = app.emit("log", LogLine { tab, line });
    })
}

async fn open_session(
    app: AppHandle,
    state: &AppState,
    tab: u64,
    params: ConnectParams,
    accept: Option<String>,
    start: Option<String>,
) -> Result<Listing> {
    state.end_session(tab).await;
    let ctx = state.context(app.clone(), tab, params)?;
    let on_link = Box::new(move |up| {
        let _ = app.emit("link", Link { tab, up });
    });
    if let Some(fingerprint) = accept {
        state.trust.accept(&ctx.trust_key(), &fingerprint)?;
    }
    let (session, mut path, mut entries) = Session::open(ctx).await?;
    if let Some(start) = start {
        match session.list(&start).await {
            Ok(listing) => (path, entries) = listing,
            Err(e) => (session.ctx.log)(format!("No se puede abrir {start}: {e}")),
        }
    }
    session.set_connections(state.settings.get().connections);
    let exact_times = session.exact_times();
    let session = Arc::new(session);
    tauri::async_runtime::spawn(Session::watch(Arc::downgrade(&session), on_link));
    state.sessions.lock().unwrap().insert(tab, session);
    Ok(Listing { path, entries, exact_times })
}

/// Conecta y devuelve la carpeta inicial. `accept` es la huella que el usuario acaba de confirmar.
#[tauri::command]
async fn connect(
    app: AppHandle,
    state: State<'_, AppState>,
    tab: u64,
    params: ConnectParams,
    accept: Option<String>,
) -> Result<Listing> {
    open_session(app, &state, tab, params, accept, None).await
}

/// Conecta con un sitio guardado. Devuelve `None` si hay que pedir la contraseña.
#[tauri::command]
async fn connect_site(
    app: AppHandle,
    state: State<'_, AppState>,
    tab: u64,
    id: String,
    password: Option<String>,
    accept: Option<String>,
) -> Result<Option<Listing>> {
    let Some(params) = state.sites.params(&id, password)? else { return Ok(None) };
    let start = state.sites.get(&id).and_then(|s| s.remote_dir);
    open_session(app, &state, tab, params, accept, start).await.map(Some)
}

#[tauri::command]
async fn disconnect(state: State<'_, AppState>, tab: u64) -> Result<()> {
    state.end_session(tab).await;
    Ok(())
}

#[tauri::command]
fn list_sites(state: State<'_, AppState>) -> Vec<Site> {
    state.sites.list()
}

/// Vuelve a leer la lista común, que puede tardar si la red no responde. Devuelve el problema que haya.
#[tauri::command]
async fn refresh_shared(app: AppHandle) -> Result<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().sites.refresh())
        .await
        .map_err(|e| AppError::other(e.to_string()))
}

#[tauri::command]
async fn save_site(state: State<'_, AppState>, site: Site, password: Option<String>) -> Result<Site> {
    state.sites.save(site, password)
}

#[tauri::command]
async fn delete_site(state: State<'_, AppState>, id: String) -> Result<()> {
    state.sites.delete(&id)?;
    state.favorites.set(&id, Default::default())
}

/// Archivo de sitios de FileZilla, si está instalado en este equipo.
#[tauri::command]
fn filezilla_file(app: AppHandle) -> Option<PathBuf> {
    let path = app.path().config_dir().ok()?.join("filezilla").join("sitemanager.xml");
    path.is_file().then_some(path)
}

/// Devuelve `None` si el archivo está cifrado y falta la clave.
#[tauri::command]
async fn import_sites(state: State<'_, AppState>, path: PathBuf, key: Option<String>) -> Result<Option<Imported>> {
    state.sites.import(&path, key.as_deref())
}

/// Con `key` lleva también las contraseñas, y todo cifrado con ella.
#[tauri::command]
async fn export_sites(state: State<'_, AppState>, path: PathBuf, key: Option<String>) -> Result<usize> {
    state.sites.export(&path, key.as_deref())
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.get()
}

/// Los cambios valen también para lo que ya está en marcha.
#[tauri::command]
async fn save_settings(
    state: State<'_, AppState>,
    settings: Settings,
    proxy_password: Option<String>,
) -> Result<Settings> {
    let settings = state.settings.set(settings, proxy_password)?;
    state.sites.share(settings.shared_dir.as_deref());
    settings.apply(&state.limits);
    let detached = state.detached.lock().unwrap().values().filter_map(Weak::upgrade).collect::<Vec<_>>();
    let open = state.sessions.lock().unwrap().values().cloned().collect::<Vec<_>>();
    for session in detached.iter().chain(&open) {
        session.set_connections(settings.connections);
    }
    Ok(settings)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct About {
    version: String,
    data_dir: PathBuf,
}

#[tauri::command]
fn about(app: AppHandle) -> Result<About> {
    let data_dir = app.path().app_local_data_dir().map_err(|e| AppError::other(e.to_string()))?;
    Ok(About { version: app.package_info().version.to_string(), data_dir })
}

/// Abre en el Explorador la carpeta con los datos del programa.
#[tauri::command]
fn open_data_dir(app: AppHandle) -> Result<()> {
    edit::show(&about(app)?.data_dir)
}

/// Abre la página del proyecto. La dirección es fija: la interfaz no puede abrir otras.
#[tauri::command]
fn open_website() -> Result<()> {
    edit::show(Path::new(WEBSITE))
}

#[tauri::command]
fn open_downloads() -> Result<()> {
    edit::show(Path::new(&format!("{WEBSITE}/releases/latest")))
}

#[tauri::command]
async fn list_remote(state: State<'_, AppState>, tab: u64, path: String) -> Result<Listing> {
    let session = state.session(tab)?;
    let (path, entries) = session.list(&path).await?;
    Ok(Listing { path, entries, exact_times: session.exact_times() })
}

#[tauri::command]
async fn make_remote_dir(state: State<'_, AppState>, tab: u64, dir: String, name: String) -> Result<()> {
    check_name(&name)?;
    state.session(tab)?.mkdir(&engine::join(&dir, &name)).await
}

#[tauri::command]
async fn rename_remote(
    state: State<'_, AppState>,
    tab: u64,
    dir: String,
    from: String,
    to: String,
) -> Result<()> {
    check_name(&to)?;
    let session = state.session(tab)?;
    let mut lease = session.browse().await?;
    let result = ops::rename(lease.client(), &engine::join(&dir, &from), &engine::join(&dir, &to)).await;
    lease.finish(result)
}

#[tauri::command]
async fn delete_remote(
    state: State<'_, AppState>,
    tab: u64,
    dir: String,
    names: Vec<String>,
) -> Result<Report> {
    let session = state.session(tab)?;
    let mut lease = session.browse().await?;
    let result = ops::delete(lease.client(), &dir, &names).await;
    lease.finish(result)
}

#[tauri::command]
async fn change_permissions(
    state: State<'_, AppState>,
    tab: u64,
    dir: String,
    names: Vec<String>,
    mode: u32,
    scope: Scope,
) -> Result<Report> {
    if mode > 0o777 {
        return Err(AppError::other("Los permisos van de 000 a 777."));
    }
    let session = state.session(tab)?;
    let mut lease = session.browse().await?;
    let result = ops::chmod(lease.client(), &dir, &names, mode, scope).await;
    lease.finish(result)
}

#[tauri::command]
async fn rename_local(dir: PathBuf, from: String, to: String) -> Result<()> {
    check_local_name(&to)?;
    local::rename(&dir, &from, &to)
}

/// Manda los elementos a la papelera.
#[tauri::command]
async fn delete_local(dir: PathBuf, names: Vec<String>) -> Result<()> {
    if !dir.is_absolute() || names.iter().any(|n| check_name(n).is_err()) {
        return Err(AppError::other("No se puede borrar eso."));
    }
    local::recycle(names.iter().map(|n| dir.join(n)).collect()).await
}

/// Raíz del árbol de carpetas: las carpetas habituales y las unidades.
#[tauri::command]
async fn local_places(app: AppHandle) -> Result<Vec<Folder>> {
    let paths = app.path();
    let usual = [
        ("Escritorio", FolderKind::Desktop, paths.desktop_dir()),
        ("Descargas", FolderKind::Downloads, paths.download_dir()),
        ("Documentos", FolderKind::Documents, paths.document_dir()),
        ("Imágenes", FolderKind::Pictures, paths.picture_dir()),
        ("Música", FolderKind::Music, paths.audio_dir()),
        ("Vídeos", FolderKind::Videos, paths.video_dir()),
    ];
    let mut places: Vec<Folder> = usual
        .into_iter()
        .filter_map(|(name, kind, path)| {
            let path = path.ok().filter(|p| p.is_dir())?;
            let path = path.to_string_lossy().into_owned();
            Some(Folder { name: name.into(), path, expandable: true, kind })
        })
        .collect();
    let drives = tauri::async_runtime::spawn_blocking(|| {
        local::drives()
            .into_iter()
            .map(|path| Folder {
                name: local::drive_label(&path),
                path,
                expandable: true,
                kind: FolderKind::Drive,
            })
            .collect::<Vec<_>>()
    });
    places.extend(drives.await.map_err(|e| AppError::other(e.to_string()))?);
    Ok(places)
}

#[tauri::command]
async fn local_folders(path: PathBuf) -> Result<Vec<Folder>> {
    tauri::async_runtime::spawn_blocking(move || local::folders(&path))
        .await
        .map_err(|e| AppError::other(e.to_string()))?
}

#[tauri::command]
async fn make_local_dir(dir: PathBuf, name: String) -> Result<()> {
    check_local_name(&name)?;
    let path = dir.join(name);
    std::fs::create_dir(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => AppError::other("Ya existe una carpeta con ese nombre."),
        _ => error::local_error(&path, e),
    })
}

fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || matches!(name, "." | "..") || name.contains(['/', '\r', '\n', '\0']) {
        return Err(AppError::other("Ese nombre no es válido."));
    }
    Ok(())
}

fn check_local_name(name: &str) -> Result<()> {
    check_name(name)?;
    if local::safe_name(name) != name {
        return Err(AppError::other("Windows no admite ese nombre."));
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
    Ok(Listing { path: shown, entries, exact_times: true })
}

/// Separa las rutas soltadas desde el Explorador en carpeta y nombre.
#[tauri::command]
fn split_paths(paths: Vec<PathBuf>) -> Vec<(String, String)> {
    paths
        .iter()
        .filter_map(|p| Some((p.parent()?.to_str()?.to_owned(), p.file_name()?.to_str()?.to_owned())))
        .collect()
}

/// Prepara una transferencia. Queda guardada hasta que se llame a `start_transfer` o a
/// `remove_transfer`.
#[tauri::command]
async fn prepare_transfer(state: State<'_, AppState>, tab: u64, request: Request) -> Result<Prepared> {
    let session = state.session(tab)?;
    if session.ctx.params.read_only && request.direction == Direction::Upload {
        return Err(AppError::read_only());
    }
    let plan = transfer::plan(&session, &state.queue.marks, &request).await?;
    let summary = plan.summary();
    let label = match &request.names[..] {
        [name] => name.clone(),
        names => format!("{} elementos", names.len()),
    };
    let id = state.queue.add(tab, session, plan, label, request.target_dir);
    Ok(Prepared { id, summary })
}

#[tauri::command]
async fn start_transfer(state: State<'_, AppState>, id: u64, on_conflict: OnConflict) -> Result<()> {
    state.queue.start(id, on_conflict).await
}

#[tauri::command]
fn list_transfers(state: State<'_, AppState>) -> Vec<JobView> {
    state.queue.list()
}

#[tauri::command]
fn pause_transfer(state: State<'_, AppState>, id: u64) {
    state.queue.pause(id)
}

/// Continúa una transferencia pausada o reintenta lo que falló.
#[tauri::command]
async fn resume_transfer(app: AppHandle, state: State<'_, AppState>, tab: u64, id: u64) -> Result<()> {
    let current = state.session_for(app, tab, id)?;
    state.queue.resume(id, current).await
}

// Asíncrona porque puede arrancar una tarea de limpieza, y para eso hace falta estar en Tokio.
#[tauri::command]
async fn cancel_transfer(app: AppHandle, state: State<'_, AppState>, tab: u64, id: u64) -> Result<()> {
    let current = state.session_for(app, tab, id).ok().flatten().map(|(_, session)| session);
    state.queue.cancel(id, current);
    Ok(())
}

#[tauri::command]
fn remove_transfer(state: State<'_, AppState>, id: u64) {
    state.queue.remove(id)
}

/// Abre un archivo del servidor en un editor de este equipo.
#[tauri::command]
async fn edit_remote(
    state: State<'_, AppState>,
    tab: u64,
    dir: String,
    name: String,
    editor: Option<String>,
) -> Result<()> {
    let session = state.session(tab)?;
    let path = state.edits.open(tab, session, &dir, &name).await?;
    edit::launch(&path, editor.as_deref())
}

#[tauri::command]
fn list_edits(state: State<'_, AppState>) -> Vec<EditView> {
    state.edits.list()
}

#[tauri::command]
async fn upload_edit(state: State<'_, AppState>, id: u64, force: bool) -> Result<Uploaded> {
    state.edits.upload(id, &state.queue.marks, force).await
}

#[tauri::command]
fn close_edit(state: State<'_, AppState>, id: u64) {
    state.edits.close(id)
}

#[tauri::command]
async fn compare_folders(state: State<'_, AppState>, tab: u64, request: sync::Request) -> Result<Comparison> {
    let session = state.session(tab)?;
    if session.ctx.params.read_only && request.mode != sync::Mode::Download {
        return Err(AppError::read_only());
    }
    let cancel = CancellationToken::new();
    if let Some(old) = state.comparing.lock().unwrap().insert(tab, cancel.clone()) {
        old.cancel();
    }
    let found = tokio::select! {
        found = sync::compare(&session, &state.queue.marks, &request) => found?,
        _ = cancel.cancelled() => return Err(AppError::Cancelled),
    };
    state.comparisons.lock().unwrap().insert(tab, (session, found.clone()));
    Ok(found)
}

/// Olvida la comparación de una pestaña, esté en marcha o terminada.
#[tauri::command]
fn cancel_compare(state: State<'_, AppState>, tab: u64) {
    if let Some(token) = state.comparing.lock().unwrap().remove(&tab) {
        token.cancel();
    }
    state.comparisons.lock().unwrap().remove(&tab);
}

/// Pone en la cola los elementos elegidos de la última comparación.
#[tauri::command]
async fn apply_sync(state: State<'_, AppState>, tab: u64, chosen: Vec<usize>) -> Result<()> {
    let found = state.comparisons.lock().unwrap().remove(&tab);
    let (session, found) =
        found.ok_or_else(|| AppError::other("La comparación ya no está disponible. Repítela."))?;
    for plan in sync::plans(&found, &chosen)? {
        let target = found.target(plan.direction);
        let id = state.queue.add(tab, session.clone(), plan, "Sincronizar".into(), target);
        state.queue.start(id, OnConflict::Overwrite).await?;
    }
    Ok(())
}

/// A partir de lo que dura esto, una transferencia merece un aviso.
const LONG: std::time::Duration = std::time::Duration::from_secs(30);

/// Avisa de que ha acabado una transferencia larga, si no se está mirando el programa.
fn announce(app: &AppHandle, job: &JobView, took: std::time::Duration) {
    let state = app.state::<AppState>();
    let watching = app.get_webview_window("main").is_none_or(|w| w.is_focused().unwrap_or(false));
    if took < LONG || job.state == JobState::Cancelled || watching || !state.settings.get().notify_finished {
        return;
    }
    let title = match (job.state, job.failed, job.direction) {
        (JobState::Failed, ..) => "Transferencia detenida",
        (_, 1.., _) => "Transferencia terminada con fallos",
        (_, _, Direction::Upload) => "Subida terminada",
        (_, _, Direction::Download) => "Bajada terminada",
    };
    let text = format!("{}, {}", job.label, job.host);
    let window = app.get_webview_window("main");
    #[cfg(windows)]
    let handle = window.as_ref().and_then(|w| w.hwnd().ok()).map_or(0, |h| h.0 as isize);
    #[cfg(not(windows))]
    let handle = 0;
    notify::show(handle, title, &text);
    if let Some(window) = window {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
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
            let handle = app.handle().clone();
            let queue = Arc::new(Queue::open(
                data.join("cola.json"),
                Arc::new(Marks::open(data.join("a-medias.json"))),
                Arc::new(move |job| {
                    let _ = handle.emit("transfer", job);
                }),
            ));
            tauri::async_runtime::spawn(queue.clone().autosave());
            let history = Arc::new(History::open(data.join("historial.jsonl")));
            let (handle, records) = (app.handle().clone(), history.clone());
            queue.on_finish(Box::new(move |job, took, files| {
                if let Ok(record) = records.add(job, files) {
                    let _ = handle.emit("history", record);
                }
                announce(&handle, job, took);
            }));
            let settings = SettingsStore::open(data.join("ajustes.json"));
            let limits = Arc::new(Limits::default());
            settings.get().apply(&limits);
            let handle = app.handle().clone();
            let edits = Arc::new(Edits::new(
                std::env::temp_dir().join("ClienteFTP"),
                Arc::new(move |edits| {
                    let _ = handle.emit("edits", edits);
                }),
            ));
            let watched = edits.clone();
            tauri::async_runtime::spawn(async move { watched.watch().await });
            let sites = Sites::open(data.join("sitios.json"));
            sites.share(settings.get().shared_dir.as_deref());
            app.manage(AppState {
                trust: Arc::new(TrustStore::open(data.join("servidores-conocidos.json"))),
                sites,
                sessions: Mutex::default(),
                detached: Mutex::default(),
                queue,
                settings,
                limits,
                edits,
                comparisons: Mutex::default(),
                comparing: Mutex::default(),
                tasks: Mutex::default(),
                favorites: Favorites::open(data.join("favoritas.json")),
                history,
                schedule: Schedule::open(data.join("programadas.json")),
                turn: Turn::new(&data),
                background_problem: Mutex::default(),
                scheduled: Mutex::default(),
            });
            tauri::async_runtime::spawn(tasks::watch(app.handle().clone()));
            tauri::async_runtime::spawn(update::clean());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            connect,
            connect_site,
            disconnect,
            list_sites,
            refresh_shared,
            save_site,
            delete_site,
            filezilla_file,
            import_sites,
            export_sites,
            get_settings,
            save_settings,
            about,
            open_data_dir,
            open_website,
            open_downloads,
            list_remote,
            make_remote_dir,
            rename_remote,
            delete_remote,
            change_permissions,
            make_local_dir,
            rename_local,
            delete_local,
            local_start,
            local_places,
            local_folders,
            list_local,
            split_paths,
            prepare_transfer,
            start_transfer,
            list_transfers,
            pause_transfer,
            resume_transfer,
            cancel_transfer,
            remove_transfer,
            edit_remote,
            list_edits,
            upload_edit,
            close_edit,
            compare_folders,
            cancel_compare,
            apply_sync,
            tasks::list_schedule,
            tasks::save_schedule,
            tasks::delete_schedule,
            tasks::run_schedule,
            tasks::set_background,
            tools::search_files,
            tools::measure_files,
            tools::cancel_task,
            tools::preview_file,
            tools::compress_files,
            tools::extract_file,
            tools::local_permissions,
            tools::local_access,
            tools::file_types,
            tools::drop_folder,
            tools::get_favorites,
            tools::set_favorites,
            tools::list_history,
            tools::clear_history,
            tools::export_history,
            tools::install_update,
            tools::restart,
        ])
        .build(tauri::generate_context!())
        .expect("no se ha podido iniciar la ventana")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                let _ = app.state::<AppState>().queue.save();
            }
        });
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
