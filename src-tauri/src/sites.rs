//! Gestor de sitios. Los datos van a un JSON y las contraseñas, aparte, al almacén de Windows. Además de
//! los propios puede haber una lista común en una carpeta de red.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    engine::{ConnectParams, Protocol},
    error::{local_error, AppError, Result},
    filezilla, secrets, store, vault,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    /// Vacío en un sitio nuevo; lo asigna `save`.
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_file: Option<String>,
    /// Carpetas que se abren al conectar.
    pub remote_dir: Option<String>,
    pub local_dir: Option<String>,
    /// Carpeta de la lista en la que aparece.
    #[serde(default)]
    pub group: Option<String>,
    /// Nombre de uno de los colores de la interfaz.
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    /// Conecta sin pasar por el proxy.
    #[serde(default)]
    pub direct: bool,
    /// Está en la lista común y no en la de este equipo.
    #[serde(default)]
    pub shared: bool,
    /// Hay una contraseña guardada en Windows.
    #[serde(default)]
    pub has_password: bool,
}

impl Site {
    fn connection(&self, password: String) -> ConnectParams {
        ConnectParams {
            protocol: self.protocol,
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            password,
            key_file: self.key_file.clone(),
            read_only: self.read_only,
            direct: self.direct,
        }
    }

    fn full_name(&self) -> String {
        match &self.group {
            Some(group) => format!("{group}/{}", self.name),
            None => self.name.clone(),
        }
    }

    /// Nombre de su contraseña en el almacén. En los comunes depende también del servidor: si otra
    /// persona lo cambia en la lista, la contraseña guardada aquí no se envía al servidor nuevo.
    fn secret(&self) -> String {
        if !self.shared {
            return self.id.clone();
        }
        let account = format!("{:?} {}", self.protocol, self.connection(String::new()).server_key());
        let digest: String = Sha256::digest(account).iter().take(8).map(|b| format!("{b:02x}")).collect();
        format!("{}-{digest}", self.id)
    }
}

/// Sitio que llega de otro programa o de otro equipo.
pub struct Incoming {
    pub site: Site,
    pub password: Option<String>,
}

/// Resultado de importar.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub added: usize,
    /// Ya estaban.
    pub repeated: usize,
    /// Nombres de los que se han añadido sin contraseña ni clave.
    pub without_password: Vec<String>,
    /// Nombres de los que usan algo que este programa no tiene.
    pub unknown: Vec<String>,
}

/// Archivo con el que se llevan los sitios a otro equipo. La lista común tiene la misma forma.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Export {
    cliente_ftp: u32,
    /// Sin contraseñas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sites: Option<Vec<Site>>,
    /// Los sitios con sus contraseñas, cifrados: una lista de `Protected`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protected: Option<vault::Sealed>,
}

#[derive(Serialize, Deserialize)]
struct Protected {
    site: Site,
    password: Option<String>,
}

#[derive(Default)]
struct Shared {
    file: Option<PathBuf>,
    sites: Vec<Site>,
    /// Por qué no se ha podido leer la última vez.
    problem: Option<String>,
}

/// Nombre de la lista común dentro de la carpeta que se elija.
const SHARED_FILE: &str = "sitios-comunes.json";

pub struct Sites {
    path: PathBuf,
    all: Mutex<Vec<Site>>,
    shared: Mutex<Shared>,
}

/// Lee la lista común. Si todavía no existe está vacía, siempre que se vea la carpeta.
fn read_shared(file: &Path) -> Result<Vec<Site>> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && file.parent().is_some_and(Path::is_dir) => {
            return Ok(Vec::new())
        }
        Err(e) => return Err(local_error(file, e)),
    };
    let list: Export = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::other(format!("{} no es una lista de sitios.", file.display())))?;
    let mut sites = list.sites.unwrap_or_default();
    for site in &mut sites {
        (site.shared, site.has_password) = (true, false);
    }
    Ok(sites)
}

fn write_shared(file: &Path, sites: &[Site]) -> Result<()> {
    let mut sites = sites.to_vec();
    for site in &mut sites {
        (site.shared, site.has_password) = (false, false);
    }
    store::save(file, &Export { cliente_ftp: 1, sites: Some(sites), protected: None })
}

fn put(sites: &mut Vec<Site>, site: &Site) {
    match sites.iter().position(|s| s.id == site.id) {
        Some(i) => sites[i] = site.clone(),
        None => sites.push(site.clone()),
    }
    sites.sort_by_key(|s| s.name.to_lowercase());
}

impl Sites {
    pub fn open(path: PathBuf) -> Self {
        // Si el archivo no se entiende se aparta en lugar de sobrescribirlo.
        let all = store::load(&path);
        if all.is_none() && path.exists() {
            let _ = std::fs::rename(&path, path.with_extension("ilegible.json"));
        }
        Self { path, all: Mutex::new(all.unwrap_or_default()), shared: Mutex::default() }
    }

    /// Copia de la lista común, para cuando no se llegue a la red.
    fn copy(&self) -> PathBuf {
        self.path.with_file_name("sitios-comunes-copia.json")
    }

    /// Elige la carpeta de la lista común.
    pub fn share(&self, dir: Option<&Path>) {
        let file = dir.map(|d| d.join(SHARED_FILE));
        let mut shared = self.shared.lock().unwrap();
        if shared.file != file {
            let had = shared.file.is_some();
            *shared = Shared { file, ..Default::default() };
            // La copia es de la otra lista.
            if had || shared.file.is_none() {
                let _ = std::fs::remove_file(self.copy());
            }
            // Mientras no se llegue a la red se enseña lo último que se vio.
            shared.sites = read_shared(&self.copy()).unwrap_or_default();
        }
    }

    /// Vuelve a leer la lista común. Puede tardar si la red no responde. Devuelve el problema que haya.
    pub fn refresh(&self) -> Option<String> {
        let file = self.shared.lock().unwrap().file.clone()?;
        let read = read_shared(&file);
        let mut shared = self.shared.lock().unwrap();
        if shared.file.as_ref() != Some(&file) {
            return None;
        }
        match read {
            Ok(sites) => {
                if shared.sites != sites || !self.copy().exists() {
                    let _ = write_shared(&self.copy(), &sites);
                }
                (shared.sites, shared.problem) = (sites, None);
            }
            Err(e) => {
                if shared.sites.is_empty() {
                    shared.sites = read_shared(&self.copy()).unwrap_or_default();
                }
                shared.problem = Some(e.to_string());
            }
        }
        shared.problem.clone()
    }

    /// Los de este equipo y los de la lista común tal como se leyó la última vez.
    pub fn list(&self) -> Vec<Site> {
        let mut all = self.all.lock().unwrap().clone();
        let mut shared = self.shared.lock().unwrap().sites.clone();
        for site in &mut shared {
            site.has_password = secrets::read(&site.secret()).is_ok_and(|p| p.is_some());
        }
        all.append(&mut shared);
        all.sort_by_key(|s| s.name.to_lowercase());
        all
    }

    fn find(&self, id: &str) -> Option<Site> {
        self.list().into_iter().find(|s| s.id == id)
    }

    /// `password`: `None` conserva la guardada y un texto vacío la borra.
    pub fn save(&self, mut site: Site, password: Option<String>) -> Result<Site> {
        site.name = site.name.trim().to_owned();
        site.group = site.group.map(|g| g.trim().to_owned()).filter(|g| !g.is_empty());
        if site.name.is_empty() || site.host.is_empty() {
            return Err(AppError::other("Escribe al menos el nombre y el servidor."));
        }
        if site.id.is_empty() {
            site.id = new_id();
        }
        let before = self.find(&site.id);
        // Al pasar de una lista a otra, la contraseña cambia de nombre en el almacén. Si en un sitio
        // común ha cambiado el servidor, no se conserva.
        let moved = before.as_ref().is_some_and(|b| b.shared != site.shared);
        let password = match (&before, password) {
            (Some(before), None) if moved => secrets::read(&before.secret())?,
            (_, password) => password,
        };
        site.has_password = match password.as_deref() {
            None if site.shared => secrets::read(&site.secret())?.is_some(),
            None => before.as_ref().is_some_and(|b| b.has_password),
            Some("") => {
                secrets::delete(&site.secret())?;
                false
            }
            Some(password) => {
                secrets::write(&site.secret(), &site.user, password)?;
                true
            }
        };
        if site.shared {
            self.change_shared(|sites| put(sites, &site))?;
        } else {
            self.change_own(|sites| put(sites, &site))?;
        }
        if let Some(before) = before {
            if moved && before.shared {
                self.change_shared(|sites| sites.retain(|s| s.id != before.id))?;
            } else if moved {
                self.change_own(|sites| sites.retain(|s| s.id != before.id))?;
            }
            if before.secret() != site.secret() {
                secrets::delete(&before.secret())?;
            }
        }
        Ok(site)
    }

    fn change_own(&self, change: impl FnOnce(&mut Vec<Site>)) -> Result<()> {
        let mut all = self.all.lock().unwrap();
        let mut next = all.clone();
        change(&mut next);
        store::save(&self.path, &next)?;
        *all = next;
        Ok(())
    }

    /// Lee la lista justo antes de cambiarla, para no deshacer lo que haya cambiado otra persona.
    fn change_shared(&self, change: impl FnOnce(&mut Vec<Site>)) -> Result<()> {
        let mut shared = self.shared.lock().unwrap();
        let file = shared.file.clone();
        let file = file.ok_or_else(|| AppError::other("Elige antes en Ajustes la carpeta de los sitios comunes."))?;
        let mut sites = read_shared(&file)?;
        change(&mut sites);
        write_shared(&file, &sites)?;
        let _ = write_shared(&self.copy(), &sites);
        for site in &mut sites {
            (site.shared, site.has_password) = (true, false);
        }
        shared.sites = sites;
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let Some(site) = self.find(id) else { return Ok(()) };
        if site.shared {
            self.change_shared(|sites| sites.retain(|s| s.id != id))?;
        } else {
            self.change_own(|sites| sites.retain(|s| s.id != id))?;
        }
        secrets::delete(&site.secret())
    }

    /// Escribe todos los sitios en `path`. Con `key` van también las contraseñas, y todo cifrado.
    pub fn export(&self, path: &Path, key: Option<&str>) -> Result<usize> {
        let sites = self.list();
        let count = sites.len();
        let clean = |site: &Site| Site { id: String::new(), has_password: false, shared: false, ..site.clone() };
        let export = match key {
            None => Export {
                cliente_ftp: 1,
                sites: Some(sites.iter().map(clean).collect()),
                protected: None,
            },
            Some(key) => {
                let mut full = Vec::new();
                for site in &sites {
                    full.push(Protected { site: clean(site), password: secrets::read(&site.secret())? });
                }
                let plain = serde_json::to_vec(&full).map_err(|e| AppError::other(e.to_string()))?;
                Export { cliente_ftp: 2, sites: None, protected: Some(vault::seal(key, &plain)?) }
            }
        };
        store::save(path, &export)?;
        Ok(count)
    }

    /// Añade los sitios de un archivo de FileZilla o de uno escrito por `export`. Devuelve `None` si
    /// el archivo está cifrado y falta la clave.
    pub fn import(&self, path: &Path, key: Option<&str>) -> Result<Option<Imported>> {
        let bytes = std::fs::read(path).map_err(|e| local_error(path, e))?;
        let text = String::from_utf8_lossy(&bytes);
        let (incoming, unknown) = if text.trim_start_matches('\u{feff}').trim_start().starts_with('<') {
            filezilla::parse(&text)?
        } else {
            let unreadable = |_| AppError::other("Ese archivo no es una lista de sitios.");
            let export: Export = serde_json::from_str(&text).map_err(unreadable)?;
            let full: Vec<Protected> = match (export.protected, export.sites, key) {
                (Some(_), _, None) => return Ok(None),
                (Some(sealed), _, Some(key)) => {
                    serde_json::from_slice(&vault::open(key, &sealed)?).map_err(unreadable)?
                }
                (None, Some(sites), _) => {
                    sites.into_iter().map(|site| Protected { site, password: None }).collect()
                }
                (None, None, _) => return Err(AppError::other("Ese archivo no es una lista de sitios.")),
            };
            (full.into_iter().map(|p| Incoming { site: p.site, password: p.password }).collect(), Vec::new())
        };
        let mut result = Imported { unknown, ..Default::default() };
        for Incoming { mut site, password } in incoming {
            site.id.clear();
            site.shared = false;
            let same = |s: &Site| {
                (s.full_name(), s.protocol, &s.host, s.port, &s.user)
                    == (site.full_name(), site.protocol, &site.host, site.port, &site.user)
            };
            if self.list().iter().any(same) {
                result.repeated += 1;
                continue;
            }
            let bare = password.is_none() && site.key_file.is_none();
            // Si Windows no guarda la contraseña, el sitio se añade igual y la pedirá.
            let (saved, bare) = match self.save(site.clone(), password.clone()) {
                Err(_) if password.is_some() => (self.save(site, None)?, true),
                saved => (saved?, bare),
            };
            if bare {
                result.without_password.push(saved.name);
            }
            result.added += 1;
        }
        Ok(Some(result))
    }

    /// Datos para conectar con una cuenta, si hay un sitio que la tenga con su contraseña.
    pub fn account(&self, server_key: &str) -> Option<ConnectParams> {
        let same = |s: &Site| s.connection(String::new()).server_key() == server_key;
        self.list().into_iter().filter(same).find_map(|site| self.params(&site.id, None).ok().flatten())
    }

    /// Datos para conectar. `None` si el sitio no tiene contraseña guardada y no se ha escrito.
    pub fn params(&self, id: &str, typed: Option<String>) -> Result<Option<ConnectParams>> {
        let site = self.find(id).ok_or_else(|| AppError::other("Ese sitio ya no existe."))?;
        let password = match typed {
            Some(password) => password,
            None => match secrets::read(&site.secret())? {
                Some(password) => password,
                // Una clave privada puede no llevar frase de paso.
                None if site.key_file.is_some() => String::new(),
                None => return Ok(None),
            },
        };
        Ok(Some(site.connection(password)))
    }

    pub fn get(&self, id: &str) -> Option<Site> {
        self.find(id)
    }
}

fn new_id() -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{:x}-{count:x}", now.as_micros())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(name: &str) -> Site {
        Site {
            id: String::new(),
            name: name.into(),
            protocol: Protocol::Sftp,
            host: "ejemplo.es".into(),
            port: 22,
            user: "ana".into(),
            key_file: None,
            remote_dir: Some("/www".into()),
            local_dir: None,
            group: None,
            color: None,
            read_only: false,
            direct: false,
            shared: false,
            has_password: false,
        }
    }

    #[test]
    fn keeps_passwords_out_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sitios.json");
        let sites = Sites::open(path.clone());
        let saved = sites.save(site(" Web "), Some("secreta".into())).unwrap();
        assert_eq!((saved.name.as_str(), saved.has_password), ("Web", true));
        assert!(!std::fs::read_to_string(&path).unwrap().contains("secreta"));

        // Editar sin tocar la contraseña la conserva, también al volver a abrir.
        sites.save(Site { port: 2222, ..saved.clone() }, None).unwrap();
        let sites = Sites::open(path);
        let params = sites.params(&saved.id, None).unwrap().unwrap();
        assert_eq!((params.port, params.password.as_str()), (2222, "secreta"));

        sites.save(saved.clone(), Some(String::new())).unwrap();
        assert!(sites.params(&saved.id, None).unwrap().is_none());
        assert_eq!(sites.params(&saved.id, Some("a mano".into())).unwrap().unwrap().password, "a mano");
        sites.delete(&saved.id).unwrap();
        assert!(sites.list().is_empty());
    }

    #[test]
    fn reads_lists_from_older_versions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sitios.json");
        let old = r#"[{"id":"1","name":"Web","protocol":"sftp","host":"h","port":22,"user":"u","keyFile":null,
            "remoteDir":null,"localDir":null,"hasPassword":false}]"#;
        std::fs::write(&path, old).unwrap();
        assert_eq!(Sites::open(path).list()[0].name, "Web");
    }

    #[test]
    fn exports_without_passwords_and_imports_once() {
        let dir = tempfile::tempdir().unwrap();
        let sites = Sites::open(dir.path().join("sitios.json"));
        let saved = sites.save(site("Web"), Some("secreta".into())).unwrap();
        let file = dir.path().join("exportado.json");
        assert_eq!(sites.export(&file, None).unwrap(), 1);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("secreta"));
        let again = sites.import(&file, None).unwrap().unwrap();
        assert_eq!(again, Imported { repeated: 1, ..Default::default() });

        let other = Sites::open(dir.path().join("otro.json"));
        let expected = Imported { added: 1, without_password: vec!["Web".into()], ..Default::default() };
        assert_eq!(other.import(&file, None).unwrap().unwrap(), expected);
        assert_eq!(other.list()[0].remote_dir.as_deref(), Some("/www"));
        assert!(!other.list()[0].has_password);
        sites.delete(&saved.id).unwrap();
    }

    #[test]
    fn exports_passwords_with_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let sites = Sites::open(dir.path().join("sitios.json"));
        let saved = sites.save(site("Web"), Some("secreta".into())).unwrap();
        let file = dir.path().join("exportado.json");
        assert!(sites.export(&file, Some("corta")).is_err());
        sites.export(&file, Some("clave maestra")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("secreta") && !text.contains("ejemplo.es"));

        let other = Sites::open(dir.path().join("otro.json"));
        assert!(other.import(&file, None).unwrap().is_none());
        assert!(other.import(&file, Some("otra distinta")).is_err());
        assert_eq!(other.import(&file, Some("clave maestra")).unwrap().unwrap().added, 1);
        let brought = &other.list()[0];
        assert_eq!(other.params(&brought.id, None).unwrap().unwrap().password, "secreta");
        other.delete(&brought.id).unwrap();
        sites.delete(&saved.id).unwrap();
    }

    #[test]
    fn shares_a_list_between_computers() {
        let dir = tempfile::tempdir().unwrap();
        let net = dir.path().join("red");
        std::fs::create_dir(&net).unwrap();
        let open = |name: &str| {
            let home = dir.path().join(name);
            std::fs::create_dir_all(&home).unwrap();
            let sites = Sites::open(home.join("sitios.json"));
            sites.share(Some(&net));
            assert_eq!(sites.refresh(), None);
            sites
        };
        let one = open("uno");
        let own = one.save(site("Web"), Some("secreta".into())).unwrap();
        // Pasar un sitio a la lista común conserva la contraseña, pero solo en este equipo.
        let common = one.save(Site { shared: true, ..own.clone() }, None).unwrap();
        assert!(common.has_password);
        assert_eq!(one.list().len(), 1);
        assert!(!std::fs::read_to_string(net.join(SHARED_FILE)).unwrap().contains("secreta"));
        assert_eq!(one.params(&common.id, None).unwrap().unwrap().password, "secreta");

        // Si otra persona cambia el servidor, la contraseña guardada no viaja al nuevo.
        let two = open("dos");
        two.save(Site { host: "otro.es".into(), ..two.list()[0].clone() }, None).unwrap();
        one.refresh();
        assert_eq!(one.list()[0].host, "otro.es");
        assert!(one.params(&common.id, None).unwrap().is_none());

        // Sin red se sigue viendo lo último, y no se puede cambiar.
        std::fs::rename(&net, dir.path().join("fuera")).unwrap();
        let again = Sites::open(dir.path().join("uno").join("sitios.json"));
        again.share(Some(&net));
        assert!(again.refresh().is_some());
        assert_eq!(again.list()[0].host, "otro.es");
        assert!(again.delete(&common.id).is_err());
        assert_eq!(again.list().len(), 1);
    }
}
