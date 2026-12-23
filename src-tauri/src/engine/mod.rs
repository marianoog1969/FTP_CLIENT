//! Motor de conexión: una interfaz común para FTP, FTPS y SFTP.

mod ftp;
pub mod proxy;
mod readonly;
mod sftp;

use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};

use crate::{
    error::{local_error, AppError, Result},
    limits::{Limiter, Limits},
    trust::TrustStore,
};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Tiempo sin recibir ni enviar nada tras el que se da la conexión por perdida.
pub const STALL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    Sftp,
    /// FTPS explícito (AUTH TLS), normalmente en el puerto 21.
    Ftps,
    /// FTPS implícito, normalmente en el puerto 990.
    FtpsImplicit,
    Ftp,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectParams {
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Nunca se escribe en el disco.
    #[serde(default, skip_serializing)]
    pub password: String,
    /// Clave privada para SFTP. Si se indica, `password` es su frase de paso.
    #[serde(default)]
    pub key_file: Option<String>,
    /// No se permite cambiar nada en el servidor.
    #[serde(default)]
    pub read_only: bool,
    /// Conecta sin pasar por el proxy de los ajustes.
    #[serde(default)]
    pub direct: bool,
}

impl ConnectParams {
    /// Identifica al servidor en el almacén de confianza.
    pub fn trust_key(&self) -> String {
        let scheme = if self.protocol == Protocol::Sftp { "ssh" } else { "tls" };
        format!("{scheme}://{}:{}", self.host.to_lowercase(), self.port)
    }

    /// Identifica la cuenta: el mismo servidor puede mostrar otros archivos a otro usuario.
    pub fn server_key(&self) -> String {
        format!("{} {}", self.trust_key(), self.user)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Dir,
    File,
    /// Enlace cuyo destino no se conoce (solo FTP).
    Link,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    pub is_link: bool,
    pub size: u64,
    /// Milisegundos desde 1970.
    pub modified: Option<i64>,
    pub permissions: Option<String>,
    pub hidden: bool,
}

/// Tamaño y fecha de un archivo del servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub size: u64,
    pub modified: Option<i64>,
}

/// Recibe los bytes a medida que se transfieren.
pub type Progress<'a> = &'a (dyn Fn(u64) + Send + Sync);

#[async_trait]
pub trait RemoteClient: Send {
    async fn home(&mut self) -> Result<String>;
    /// Devuelve la ruta real de la carpeta y su contenido.
    async fn list(&mut self, path: &str) -> Result<(String, Vec<Entry>)>;
    async fn mkdir(&mut self, path: &str) -> Result<()>;
    async fn remove_file(&mut self, path: &str) -> Result<()>;
    /// Borra una carpeta vacía.
    async fn remove_dir(&mut self, path: &str) -> Result<()>;
    async fn rename(&mut self, from: &str, to: &str) -> Result<()>;
    /// Cambia los nueve permisos básicos (`mode` va de 0 a 0o777).
    async fn chmod(&mut self, path: &str, mode: u32) -> Result<()>;
    /// `None` si no existe o si el servidor no sabe decirlo.
    async fn stat(&mut self, path: &str) -> Result<Option<Stat>>;
    async fn set_modified(&mut self, path: &str, modified: i64) -> Result<()>;
    /// Las fechas de los listados son exactas. Si no, hay que pedirlas con `stat`.
    fn exact_times(&self) -> bool;
    /// Un enlace puede aparecer en los listados como si fuera una carpeta.
    fn hides_links(&self) -> bool;
    /// Lee desde `offset` hasta el final del archivo.
    async fn read_tail(&mut self, path: &str, offset: u64) -> Result<Vec<u8>>;
    /// Descarga en `local` a partir de `offset`, conservando lo que ya tenga hasta ahí.
    /// Devuelve el tamaño final.
    async fn download(&mut self, remote: &str, local: &Path, offset: u64, progress: Progress<'_>)
        -> Result<u64>;
    /// Sube a partir de `offset`, conservando lo que el servidor ya tenga hasta ahí.
    async fn upload(&mut self, local: &Path, remote: &str, offset: u64, progress: Progress<'_>)
        -> Result<u64>;
    async fn quit(&mut self);
}

/// Recibe las líneas del registro de una conexión.
pub type Log = Arc<dyn Fn(String) + Send + Sync>;

/// Datos que comparten todas las conexiones de una misma sesión.
#[derive(Clone)]
pub struct Context {
    pub params: ConnectParams,
    pub trust: Arc<TrustStore>,
    pub log: Log,
    pub limits: Arc<Limits>,
    pub proxy: Option<proxy::Proxy>,
    /// El servidor no usa UTF-8 en los nombres (solo FTP).
    legacy_names: Arc<AtomicBool>,
}

impl Context {
    pub fn new(
        params: ConnectParams,
        trust: Arc<TrustStore>,
        log: Log,
    ) -> Self {
        Self { params, trust, log, limits: Arc::default(), proxy: None, legacy_names: Arc::default() }
    }

    fn log(&self, line: impl Into<String>) {
        (self.log)(line.into());
    }

    fn legacy(&self) -> bool {
        self.legacy_names.load(Ordering::Relaxed)
    }

    pub fn trust_key(&self) -> String {
        self.params.trust_key()
    }

    pub fn server_key(&self) -> String {
        self.params.server_key()
    }
}

pub async fn connect(ctx: &Context) -> Result<Box<dyn RemoteClient>> {
    let connecting = async {
        let client = match ctx.params.protocol {
            Protocol::Sftp => Box::new(sftp::SftpClient::connect(ctx).await?) as Box<dyn RemoteClient>,
            _ => Box::new(ftp::FtpClient::connect(ctx).await?),
        };
        Ok(if ctx.params.read_only { Box::new(readonly::ReadOnly(client)) } else { client })
    };
    // Margen para la negociación y el inicio de sesión, además de la conexión TCP.
    tokio::time::timeout(CONNECT_TIMEOUT * 3, connecting)
        .await
        .unwrap_or_else(|_| {
            Err(AppError::lost(format!("{} no termina de responder.", ctx.params.host)))
        })
}

/// Abre la conexión TCP probando todas las direcciones del servidor.
async fn open_tcp(ctx: &Context) -> Result<TcpStream> {
    let ConnectParams { host, port, .. } = &ctx.params;
    if let Some(proxy) = &ctx.proxy {
        ctx.log(format!("Conectando con {host}:{port} a través del proxy {}:{}", proxy.host, proxy.port));
        return proxy.connect(host, *port).await.map_err(AppError::lost);
    }
    let addresses: Vec<_> = tokio::net::lookup_host((host.as_str(), *port))
        .await
        .map_err(|_| AppError::lost(format!("No se encuentra el servidor {host}. Revisa el nombre.")))?
        .collect();
    let mut last = format!("No se encuentra el servidor {host}.");
    for address in addresses {
        ctx.log(format!("Conectando con {address}"));
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                last = format!("{host} rechaza la conexión en el puerto {port}. Revisa el puerto y el protocolo.");
            }
            Ok(Err(e)) => last = format!("No se puede conectar con {host}: {e}"),
            Err(_) => last = format!("{host} no responde en el puerto {port}."),
        }
    }
    Err(AppError::lost(last))
}

/// Un fallo de copia puede venir del disco o de la red, y se tratan distinto.
enum CopyError {
    Read(std::io::Error),
    Write(std::io::Error),
}

async fn copy<R, W>(
    from: &mut R,
    to: &mut W,
    limiter: Option<&Limiter>,
    progress: Progress<'_>,
) -> std::result::Result<u64, CopyError>
where
    R: AsyncRead + Unpin + ?Sized,
    W: AsyncWrite + Unpin + ?Sized,
{
    let stalled = || std::io::Error::from(std::io::ErrorKind::TimedOut);
    let mut buffer = vec![0u8; 256 * 1024];
    let mut total = 0;
    loop {
        let chunk = limiter.map_or(buffer.len(), |l| l.chunk(buffer.len()));
        let read = tokio::time::timeout(STALL_TIMEOUT, from.read(&mut buffer[..chunk]))
            .await
            .unwrap_or_else(|_| Err(stalled()))
            .map_err(CopyError::Read)?;
        if read == 0 {
            return Ok(total);
        }
        if let Some(limiter) = limiter {
            limiter.take(read).await;
        }
        tokio::time::timeout(STALL_TIMEOUT, to.write_all(&buffer[..read]))
            .await
            .unwrap_or_else(|_| Err(stalled()))
            .map_err(CopyError::Write)?;
        total += read as u64;
        progress(read as u64);
    }
}

fn network_error(error: std::io::Error) -> AppError {
    match error.kind() {
        std::io::ErrorKind::TimedOut => AppError::lost("El servidor ha dejado de responder."),
        // russh-sftp avisa de un corte con un error suyo, que no es una respuesta del servidor.
        std::io::ErrorKind::Other if sftp::is_cut(&error) => {
            AppError::lost("Se ha perdido la conexión.")
        }
        // Así llegan los rechazos de SFTP a mitad de archivo, como un disco lleno.
        std::io::ErrorKind::Other => {
            AppError::other(format!("El servidor ha interrumpido la transferencia: {error}"))
        }
        _ => AppError::lost(format!("Se ha perdido la conexión: {error}")),
    }
}

fn download_error(local: &Path, error: CopyError) -> AppError {
    match error {
        CopyError::Read(e) => network_error(e),
        CopyError::Write(e) => local_error(local, e),
    }
}

fn upload_error(local: &Path, error: CopyError) -> AppError {
    match error {
        CopyError::Read(e) => local_error(local, e),
        CopyError::Write(e) => network_error(e),
    }
}

fn millis(time: std::time::SystemTime) -> Option<i64> {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
        .filter(|ms| *ms > 0)
}

/// Abre el destino de una descarga dejando solo sus primeros `offset` bytes.
async fn open_partial(local: &Path, offset: u64) -> Result<tokio::fs::File> {
    let open = async {
        let mut options = tokio::fs::OpenOptions::new();
        let mut file = options.write(true).create(true).truncate(offset == 0).open(local).await?;
        if offset > 0 {
            file.set_len(offset).await?;
            file.seek(std::io::SeekFrom::Start(offset)).await?;
        }
        Ok(file)
    };
    open.await.map_err(|e| local_error(local, e))
}

async fn open_source(local: &Path, offset: u64) -> Result<tokio::fs::File> {
    let open = async {
        let mut file = tokio::fs::File::open(local).await?;
        if offset > 0 {
            file.seek(std::io::SeekFrom::Start(offset)).await?;
        }
        Ok(file)
    };
    open.await.map_err(|e| local_error(local, e))
}

/// Carpeta que contiene `path`.
pub fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rfind('/') {
        None | Some(0) => "/",
        Some(end) => &path[..end],
    }
}

/// Une una carpeta remota y un nombre.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn permission_text(mode: u32) -> String {
    (0..9)
        .rev()
        .zip("rwx".chars().cycle())
        .map(|(bit, letter)| if mode & (1 << bit) != 0 { letter } else { '-' })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_permissions() {
        assert_eq!(super::permission_text(0o100754), "rwxr-xr--");
    }

    #[test]
    fn finds_the_parent() {
        for (path, expected) in [("/a/b", "/a"), ("/a", "/"), ("/", "/"), ("/a/b/", "/a")] {
            assert_eq!(super::parent(path), expected);
        }
    }
}
