//! SFTP sobre russh y russh-sftp.

use std::{path::Path, sync::Arc, time::Duration};

use async_trait::async_trait;
use russh::{
    client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse},
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
    Disconnect,
};
use russh_sftp::{
    client::{error::Error as SftpError, SftpSession},
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use super::{
    copy, download_error, join, network_error, open_partial, open_source, open_tcp, permission_text,
    upload_error, Context, CopyError, Entry, EntryKind, Progress, RemoteClient, Stat, STALL_TIMEOUT,
};
use crate::{
    error::{local_error, AppError, Result, TrustSubject},
    limits::Limits,
};

pub struct SftpClient {
    ssh: Handle<HostKeyCheck>,
    sftp: SftpSession,
    limits: Arc<Limits>,
}

/// Error del manejador de russh: transporta el rechazo de la clave hasta `connect`.
#[derive(Debug)]
pub enum SshError {
    Untrusted(AppError),
    Ssh(russh::Error),
}

impl From<russh::Error> for SshError {
    fn from(e: russh::Error) -> Self {
        Self::Ssh(e)
    }
}

pub struct HostKeyCheck {
    host: String,
    accepted: Option<String>,
}

impl client::Handler for HostKeyCheck {
    type Error = SshError;

    async fn check_server_key(&mut self, server: &PublicKeyOrCertificate) -> std::result::Result<bool, SshError> {
        let (fingerprint, algorithm) = match server {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                (key.fingerprint(HashAlg::Sha256).to_string(), key.algorithm().to_string())
            }
            PublicKeyOrCertificate::Certificate(cert) => (
                cert.public_key().fingerprint(HashAlg::Sha256).to_string(),
                cert.algorithm().to_string(),
            ),
        };
        if self.accepted.as_deref() == Some(&fingerprint) {
            return Ok(true);
        }
        Err(SshError::Untrusted(AppError::Untrusted {
            subject: TrustSubject::HostKey,
            host: self.host.clone(),
            fingerprint,
            previous: self.accepted.clone(),
            detail: format!("Clave de tipo {algorithm}."),
        }))
    }
}

impl SftpClient {
    pub async fn connect(ctx: &Context) -> Result<Self> {
        let params = &ctx.params;
        let tcp = open_tcp(ctx).await?;
        let mut config = client::Config::default();
        config.keepalive_interval = Some(Duration::from_secs(30));
        config.nodelay = true;
        let check = HostKeyCheck {
            host: params.host.clone(),
            accepted: ctx.trust.get(&ctx.trust_key()),
        };
        let mut ssh = client::connect_stream(Arc::new(config), tcp, check).await.map_err(|e| match e {
            SshError::Untrusted(e) => e,
            SshError::Ssh(e) => AppError::lost(format!("No se ha podido iniciar SSH: {e}")),
        })?;
        ctx.log("Conexión cifrada con SSH");

        authenticate(&mut ssh, ctx).await?;
        ctx.log("Sesión iniciada");

        let channel = ssh.channel_open_session().await.map_err(ssh_error)?;
        channel.request_subsystem(true, "sftp").await.map_err(ssh_error)?;
        let sftp = SftpSession::new(channel.into_stream()).await.map_err(|_| {
            AppError::other("La sesión SSH funciona, pero el servidor no ofrece SFTP a este usuario.")
        })?;
        sftp.set_timeout(STALL_TIMEOUT.as_secs());
        Ok(Self { ssh, sftp, limits: ctx.limits.clone() })
    }

    /// Los enlaces se resuelven para saber si llevan a una carpeta.
    async fn describe(&self, dir: &str, name: String, mut attrs: FileAttributes) -> Entry {
        let is_link = attrs.file_type().is_symlink();
        if is_link {
            if let Ok(target) = self.sftp.metadata(join(dir, &name)).await {
                attrs = target;
            }
        }
        Entry {
            hidden: name.starts_with('.'),
            kind: if attrs.file_type().is_dir() { EntryKind::Dir } else { EntryKind::File },
            is_link,
            size: attrs.size.unwrap_or(0),
            modified: attrs.mtime.map(|s| i64::from(s) * 1000),
            permissions: attrs.permissions.map(permission_text),
            name,
        }
    }
}

async fn authenticate(ssh: &mut Handle<HostKeyCheck>, ctx: &Context) -> Result<()> {
    let params = &ctx.params;
    let user = params.user.as_str();

    if let Some(path) = params.key_file.as_deref().filter(|p| !p.is_empty()) {
        let secret = tokio::fs::read_to_string(path)
            .await
            .map_err(|e| local_error(Path::new(path), e))?;
        let phrase = Some(params.password.as_str()).filter(|p| !p.is_empty());
        let key = russh::keys::decode_secret_key(&secret, phrase).map_err(|_| AppError::Auth {
            message: match phrase {
                None => "No se puede leer la clave privada. Si está protegida, escribe su frase de paso.",
                Some(_) => "No se puede leer la clave privada. Revisa la frase de paso y el archivo.",
            }
            .into(),
        })?;
        let hash = if key.algorithm().is_rsa() {
            ssh.best_supported_rsa_hash().await.map_err(ssh_error)?.flatten()
        } else {
            None
        };
        let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
        return match ssh.authenticate_publickey(user, key).await.map_err(ssh_error)? {
            AuthResult::Success => Ok(()),
            AuthResult::Failure { partial_success: true, .. } => Err(AppError::Auth {
                message: "El servidor acepta la clave, pero pide además otro método de acceso.".into(),
            }),
            AuthResult::Failure { .. } => Err(AppError::Auth {
                message: "El servidor no acepta el usuario o esta clave.".into(),
            }),
        };
    }

    let remaining = match ssh
        .authenticate_password(user, params.password.as_str())
        .await
        .map_err(ssh_error)?
    {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    // Algunos servidores solo piden la contraseña de forma interactiva.
    let password_disabled = !remaining.contains(&russh::MethodKind::Password);
    if password_disabled && remaining.contains(&russh::MethodKind::KeyboardInteractive) {
        let mut reply = ssh
            .authenticate_keyboard_interactive_start(user, None)
            .await
            .map_err(ssh_error)?;
        for _ in 0..4 {
            match reply {
                KeyboardInteractiveAuthResponse::Success => return Ok(()),
                KeyboardInteractiveAuthResponse::Failure { .. } => break,
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    // Solo se contesta a lo que no se muestra al escribir: la contraseña.
                    let answers = prompts
                        .iter()
                        .map(|p| if p.echo { String::new() } else { params.password.clone() })
                        .collect();
                    reply = ssh
                        .authenticate_keyboard_interactive_respond(answers)
                        .await
                        .map_err(ssh_error)?;
                }
            }
        }
    } else if password_disabled {
        return Err(AppError::Auth {
            message: "Este servidor no admite contraseña. Elige un archivo de clave privada.".into(),
        });
    }
    Err(AppError::Auth { message: "El servidor no acepta el usuario o la contraseña.".into() })
}

#[async_trait]
impl RemoteClient for SftpClient {
    async fn home(&mut self) -> Result<String> {
        let path = self.sftp.canonicalize(".").await.map_err(|e| sftp_error(".", e))?;
        Ok(path.to_string_lossy().into_owned())
    }

    async fn list(&mut self, path: &str) -> Result<(String, Vec<Entry>)> {
        let real = self.sftp.canonicalize(path).await.map_err(|e| sftp_error(path, e))?;
        let real = real.to_string_lossy().into_owned();
        let mut entries = Vec::new();
        for item in self.sftp.read_dir(&real).await.map_err(|e| sftp_error(path, e))? {
            let name = item.file_name().to_string_lossy().into_owned();
            // Un nombre con barra no es un nombre: podría sacar una descarga de su carpeta.
            if matches!(name.as_str(), "" | "." | "..") || name.contains('/') {
                continue;
            }
            entries.push(self.describe(&real, name, item.metadata()).await);
        }
        Ok((real, entries))
    }

    async fn mkdir(&mut self, path: &str) -> Result<()> {
        self.sftp.create_dir(path).await.map_err(|e| sftp_error(path, e))
    }

    async fn remove_file(&mut self, path: &str) -> Result<()> {
        self.sftp.remove_file(path).await.map_err(|e| sftp_error(path, e))
    }

    async fn remove_dir(&mut self, path: &str) -> Result<()> {
        self.sftp.remove_dir(path).await.map_err(|e| sftp_error(path, e))
    }

    async fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.sftp.rename(from, to).await.map_err(|e| sftp_error(from, e))
    }

    async fn chmod(&mut self, path: &str, mode: u32) -> Result<()> {
        let current = self.sftp.metadata(path).await.map_err(|e| sftp_error(path, e))?;
        // Se conservan los bits especiales (setuid, setgid y sticky).
        let special = current.permissions.unwrap_or(0) & 0o7000;
        let change = FileAttributes { permissions: Some(special | mode), ..FileAttributes::empty() };
        self.sftp.set_metadata(path, change).await.map_err(|e| sftp_error(path, e))
    }

    async fn stat(&mut self, path: &str) -> Result<Option<Stat>> {
        match self.sftp.metadata(path).await {
            Ok(attrs) => Ok(attrs.size.map(|size| Stat { size, modified: attrs.mtime.map(|s| i64::from(s) * 1000) })),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(None),
            Err(e) => Err(sftp_error(path, e)),
        }
    }

    async fn set_modified(&mut self, path: &str, modified: i64) -> Result<()> {
        let Ok(seconds) = u32::try_from(modified / 1000) else { return Ok(()) };
        // El protocolo manda las dos fechas juntas.
        let change =
            FileAttributes { atime: Some(seconds), mtime: Some(seconds), ..FileAttributes::empty() };
        match self.sftp.set_metadata(path, change).await.map_err(|e| sftp_error(path, e)) {
            Err(e) if e.is_lost() => Err(e),
            _ => Ok(()),
        }
    }

    fn exact_times(&self) -> bool {
        true
    }

    fn hides_links(&self) -> bool {
        false
    }

    async fn read_tail(&mut self, path: &str, offset: u64) -> Result<Vec<u8>> {
        let mut source = self.sftp.open(path).await.map_err(|e| sftp_error(path, e))?;
        source.seek(std::io::SeekFrom::Start(offset)).await.map_err(network_error)?;
        let mut tail = Vec::new();
        copy(&mut source, &mut tail, None, &|_| {})
            .await
            .map_err(|(CopyError::Read(e) | CopyError::Write(e))| network_error(e))?;
        let _ = source.close().await;
        Ok(tail)
    }

    async fn download(
        &mut self,
        remote: &str,
        local: &Path,
        offset: u64,
        progress: Progress<'_>,
    ) -> Result<u64> {
        let mut source = self.sftp.open(remote).await.map_err(|e| sftp_error(remote, e))?;
        if offset > 0 {
            source.seek(std::io::SeekFrom::Start(offset)).await.map_err(network_error)?;
        }
        let mut file = open_partial(local, offset).await?;
        let total = copy(&mut source, &mut file, Some(&self.limits.download), progress)
            .await
            .map_err(|e| download_error(local, e))?;
        file.flush().await.map_err(|e| local_error(local, e))?;
        let _ = source.close().await;
        Ok(offset + total)
    }

    async fn upload(
        &mut self,
        local: &Path,
        remote: &str,
        offset: u64,
        progress: Progress<'_>,
    ) -> Result<u64> {
        let mut file = open_source(local, offset).await?;
        let mut flags = OpenFlags::CREATE | OpenFlags::WRITE;
        if offset == 0 {
            flags |= OpenFlags::TRUNCATE;
        }
        let mut target =
            self.sftp.open_with_flags(remote, flags).await.map_err(|e| sftp_error(remote, e))?;
        if offset > 0 {
            target.seek(std::io::SeekFrom::Start(offset)).await.map_err(network_error)?;
        }
        let total = copy(&mut file, &mut target, Some(&self.limits.upload), progress)
            .await
            .map_err(|e| upload_error(local, e))?;
        // Cerrar espera a que el servidor confirme todas las escrituras.
        target
            .close()
            .await
            .map_err(|e| AppError::other(format!("El servidor no ha podido guardar {remote}: {e}")))?;
        let total = offset + total;
        if offset > 0 && self.stat(remote).await?.is_some_and(|s| s.size != total) {
            return Err(AppError::CannotResume);
        }
        Ok(total)
    }

    async fn quit(&mut self) {
        let _ = self.sftp.close().await;
        let bye = self.ssh.disconnect(Disconnect::ByApplication, "", "");
        let _ = tokio::time::timeout(Duration::from_secs(2), bye).await;
    }
}

fn ssh_error(error: impl std::fmt::Display) -> AppError {
    AppError::lost(format!("Se ha perdido la conexión SSH: {error}"))
}

pub(super) fn is_cut(error: &std::io::Error) -> bool {
    let inner = error.get_ref().and_then(|e| e.downcast_ref::<SftpError>());
    inner.is_some_and(|e| !matches!(e, SftpError::Status(_) | SftpError::Limited(_)))
}

fn sftp_error(path: &str, error: SftpError) -> AppError {
    match error {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => AppError::other(format!("No existe {path} en el servidor.")),
            StatusCode::PermissionDenied => {
                AppError::other(format!("No tienes permiso en el servidor para {path}."))
            }
            StatusCode::NoConnection | StatusCode::ConnectionLost => ssh_error(status.error_message),
            _ => AppError::other(format!("{path}: el servidor responde «{}».", status.error_message)),
        },
        SftpError::Timeout => network_error(std::io::ErrorKind::TimedOut.into()),
        SftpError::Limited(e) => AppError::other(e),
        e => ssh_error(e),
    }
}
