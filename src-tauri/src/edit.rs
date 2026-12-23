//! Edición de archivos del servidor: se abre una copia local y, al guardarla, se puede subir.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use serde::Serialize;

use crate::{
    engine::{join, Stat},
    error::{local_error, AppError, Result},
    local::safe_name,
    marks::{local_stat, Marks},
    session::{timed, Session},
    transfer::remote_key,
};

/// Por encima de esto no es un archivo que se edite a mano.
const MAX_SIZE: u64 = 100 << 20;

/// Documentos que se abren con su programa habitual. Todo lo demás va al editor de texto: abrir un
/// .js, un .bat o un .exe «con su programa» lo ejecutaría.
const DOCUMENTS: [&str; 22] = [
    "docx", "xlsx", "pptx", "doc", "xls", "ppt", "odt", "ods", "odp", "rtf", "pdf", "png", "jpg", "jpeg",
    "gif", "bmp", "webp", "tif", "tiff", "psd", "ai", "ico",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditView {
    pub id: u64,
    pub tab: u64,
    pub host: String,
    pub name: String,
    /// Carpeta del servidor en la que está.
    pub dir: String,
    /// Hay cambios guardados que no se han subido.
    pub changed: bool,
    pub uploading: bool,
}

struct Edit {
    session: Arc<Session>,
    remote: String,
    folder: PathBuf,
    local: PathBuf,
    /// Cómo estaba en el servidor al abrirlo o al subirlo por última vez.
    base: Option<Stat>,
    /// Última versión local que coincide con la del servidor.
    synced: Option<Stat>,
    view: EditView,
}

type Emit = Arc<dyn Fn(Vec<EditView>) + Send + Sync>;

pub struct Edits {
    root: PathBuf,
    all: Mutex<BTreeMap<u64, Edit>>,
    next: AtomicU64,
    emit: Emit,
}

/// Resultado de subir los cambios.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Uploaded {
    Done,
    /// Alguien ha cambiado el archivo en el servidor desde que se abrió.
    Conflict,
}

impl Edits {
    pub fn new(root: PathBuf, emit: Emit) -> Self {
        Self { root, all: Mutex::default(), next: AtomicU64::new(1), emit }
    }

    pub fn list(&self) -> Vec<EditView> {
        self.all.lock().unwrap().values().map(|e| e.view.clone()).collect()
    }

    fn notify(&self) {
        (self.emit)(self.list());
    }

    /// Descarga una copia y devuelve su ruta. Si ya se estaba editando, devuelve la que hay.
    pub async fn open(&self, tab: u64, session: Arc<Session>, dir: &str, name: &str) -> Result<PathBuf> {
        let remote = join(dir, name);
        let key = remote_key(&session, &remote);
        let already = self.all.lock().unwrap().values().find_map(|e| {
            (remote_key(&e.session, &e.remote) == key).then(|| e.local.clone())
        });
        if let Some(local) = already {
            return Ok(local);
        }

        let id = self.next.fetch_add(1, Ordering::Relaxed);
        // El número de proceso evita chocar con otra ventana de la aplicación.
        let folder = self.root.join(format!("{}-{id}", std::process::id()));
        std::fs::create_dir_all(&folder).map_err(|e| local_error(&folder, e))?;
        let local = folder.join(safe_name(name));
        let copied = fetch(&session, &remote, &local).await;
        let base = match copied {
            Ok(base) => base,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(e);
            }
        };
        let view = EditView {
            id,
            tab,
            host: session.ctx.params.host.clone(),
            name: name.to_owned(),
            dir: dir.to_owned(),
            changed: false,
            uploading: false,
        };
        let synced = local_stat(&local);
        let edit = Edit { session, remote, folder, local: local.clone(), base, synced, view };
        self.all.lock().unwrap().insert(id, edit);
        self.notify();
        Ok(local)
    }

    /// Vigila las copias hasta que se cierre la aplicación.
    pub async fn watch(&self) {
        let mut seen: BTreeMap<u64, Option<Stat>> = BTreeMap::new();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if self.check(&mut seen) {
                self.notify();
            }
        }
    }

    /// Mira si se han guardado cambios. Espera a que dos lecturas seguidas coincidan, porque el
    /// programa puede estar todavía escribiendo.
    fn check(&self, seen: &mut BTreeMap<u64, Option<Stat>>) -> bool {
        let mut news = false;
        for (id, edit) in self.all.lock().unwrap().iter_mut() {
            let now = local_stat(&edit.local);
            let stable = seen.insert(*id, now) == Some(now);
            let changed = now.is_some() && now != edit.synced;
            if stable && !edit.view.uploading && changed != edit.view.changed {
                edit.view.changed = changed;
                news = true;
            }
        }
        news
    }

    fn set_uploading(&self, id: u64, uploading: bool) {
        if let Some(edit) = self.all.lock().unwrap().get_mut(&id) {
            edit.view.uploading = uploading;
        }
        self.notify();
    }

    pub async fn upload(&self, id: u64, marks: &Marks, force: bool) -> Result<Uploaded> {
        let (session, remote, local, base) = {
            let all = self.all.lock().unwrap();
            let edit = all.get(&id).ok_or_else(|| AppError::other("Ese archivo ya no se está editando."))?;
            if edit.view.uploading {
                return Err(AppError::other("Ya se está subiendo."));
            }
            (edit.session.clone(), edit.remote.clone(), edit.local.clone(), edit.base)
        };
        self.set_uploading(id, true);
        // Se anota antes de leerlo: si se vuelve a guardar durante la subida, contará como cambio.
        let sent = local_stat(&local);
        let result = send(&session, &remote, &local, base, force).await;
        session.release().await;
        if let Ok(Some(base)) = &result {
            marks.forget(&remote_key(&session, &remote));
            if let Some(edit) = self.all.lock().unwrap().get_mut(&id) {
                edit.base = *base;
                edit.synced = sent;
                edit.view.changed = false;
            }
        }
        self.set_uploading(id, false);
        Ok(if result?.is_some() { Uploaded::Done } else { Uploaded::Conflict })
    }

    /// Deja de vigilar el archivo y borra la copia.
    pub fn close(&self, id: u64) {
        if let Some(edit) = self.all.lock().unwrap().remove(&id) {
            let _ = std::fs::remove_dir_all(edit.folder);
        }
        self.notify();
    }
}

async fn fetch(session: &Session, remote: &str, local: &Path) -> Result<Option<Stat>> {
    let mut lease = session.browse().await?;
    let work = async {
        let client = lease.client();
        let stat = timed(client.stat(remote)).await?;
        if stat.is_some_and(|s| s.size > MAX_SIZE) {
            return Err(AppError::other("Es demasiado grande para editarlo aquí. Bájalo y súbelo después."));
        }
        client.download(remote, local, 0, &|_| {}).await?;
        Ok(stat)
    };
    let result = work.await;
    lease.finish(result)
}

/// Devuelve cómo ha quedado en el servidor, o `None` si allí ha cambiado y no se ha tocado.
async fn send(
    session: &Session,
    remote: &str,
    local: &Path,
    base: Option<Stat>,
    force: bool,
) -> Result<Option<Option<Stat>>> {
    let mut lease = session.browse().await?;
    let work = async {
        let client = lease.client();
        if !force && timed(client.stat(remote)).await? != base {
            return Ok(None);
        }
        client.upload(local, remote, 0, &|_| {}).await?;
        Ok(Some(timed(client.stat(remote)).await?))
    };
    let result = work.await;
    lease.finish(result)
}

/// Abre la copia con el editor elegido o, si es un documento, con su programa habitual.
pub fn launch(path: &Path, editor: Option<&str>) -> Result<()> {
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if DOCUMENTS.contains(&extension.as_str()) {
        return show(path);
    }
    let editor = editor.filter(|e| !e.is_empty()).unwrap_or("notepad.exe");
    std::process::Command::new(editor)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| AppError::other(format!("No se puede abrir el editor {editor}: {e}")))
}

/// Lo abre con el programa que Windows tenga asociado.
#[cfg(windows)]
pub fn show(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let null = std::ptr::null();
    let code = unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), null, null, SW_SHOWNORMAL)
    };
    // Según la documentación, por encima de 32 ha ido bien.
    if code as isize > 32 {
        Ok(())
    } else {
        Err(AppError::other("Windows no tiene ningún programa para abrirlo."))
    }
}

#[cfg(not(windows))]
pub fn show(path: &Path) -> Result<()> {
    std::process::Command::new("xdg-open")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| AppError::other(e.to_string()))
}
