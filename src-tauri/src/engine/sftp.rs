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
    protocol::{FileAttributes, StatusCode},
};
use tokio::io::AsyncWriteExt;

use super::{
    copy, download_error, join, network_error, open_tcp, upload_error, Context, Entry, EntryKind, Progress,
    RemoteClient, STALL_TIMEOUT,
};
use crate::error::{local_error, AppError, Result, TrustSubject};

pub struct SftpClient {
    ssh: Handle<HostKeyCheck>,
    sftp: SftpSession,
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
        Ok(Self { ssh, sftp })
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

    async fn download(&mut self, remote: &str, local: &Path, progress: Progress<'_>) -> Result<u64> {
        let mut source = self.sftp.open(remote).await.map_err(|e| sftp_error(remote, e))?;
        let mut file = tokio::fs::File::create(local).await.map_err(|e| local_error(local, e))?;
        let total = copy(&mut source, &mut file, progress)
            .await
            .map_err(|e| download_error(local, e))?;
        file.flush().await.map_err(|e| local_error(local, e))?;
        let _ = source.close().await;
        Ok(total)
    }

    async fn upload(&mut self, local: &Path, remote: &str, progress: Progress<'_>) -> Result<u64> {
        let mut file = tokio::fs::File::open(local).await.map_err(|e| local_error(local, e))?;
        let mut target = self.sftp.create(remote).await.map_err(|e| sftp_error(remote, e))?;
        let total = copy(&mut file, &mut target, progress)
            .await
            .map_err(|e| upload_error(local, e))?;
        // Cerrar espera a que el servidor confirme todas las escrituras.
        target
            .close()
            .await
            .map_err(|e| AppError::other(format!("El servidor no ha podido guardar {remote}: {e}")))?;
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
}
