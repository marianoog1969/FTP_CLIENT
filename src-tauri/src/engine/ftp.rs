//! FTP y FTPS sobre suppaftp.

use std::{
    path::Path,
    sync::{atomic::Ordering, Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    ClientConfig, DigitallySignedStruct, SignatureScheme,
};
use sha2::{Digest, Sha256};
use suppaftp::{
    list::ListParser,
    tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream},
    types::FileType,
    Encoding, FtpError, Mode, Status,
};
use tokio::{io::AsyncWriteExt, net::TcpStream};

use super::{
    copy, download_error, millis, network_error, open_tcp, upload_error, Context, CopyError, Entry,
    EntryKind, Progress, Protocol, RemoteClient, CONNECT_TIMEOUT, STALL_TIMEOUT,
};
use crate::error::{local_error, AppError, Result, TrustSubject};

pub struct FtpClient {
    stream: AsyncRustlsFtpStream,
    has_mlsd: bool,
}

impl FtpClient {
    pub async fn connect(ctx: &Context) -> Result<Self> {
        let params = &ctx.params;
        let tcp = open_tcp(ctx).await?;

        let stream = if params.protocol == Protocol::Ftp {
            AsyncRustlsFtpStream::connect_with_stream(tcp).await.map_err(ftp_error)?
        } else {
            let verifier = Arc::new(PinningVerifier::new(ctx)?);
            // La misma configuración sirve para el canal de datos, así que la sesión TLS se
            // reanuda: muchos servidores lo exigen.
            let config = ClientConfig::builder_with_provider(crypto_provider())
                .with_safe_default_protocol_versions()
                .map_err(|e| AppError::other(e.to_string()))?
                .dangerous()
                .with_custom_certificate_verifier(verifier.clone())
                .with_no_client_auth();
            let connector =
                AsyncRustlsConnector::from(tokio_rustls::TlsConnector::from(Arc::new(config)));
            let secured = if params.protocol == Protocol::FtpsImplicit {
                AsyncRustlsFtpStream::connect_secure_implicit_with_stream(tcp, connector, &params.host).await
            } else {
                match AsyncRustlsFtpStream::connect_with_stream(tcp).await {
                    Ok(plain) => plain.into_secure(connector, &params.host).await,
                    Err(e) => Err(e),
                }
            };
            match secured {
                Ok(stream) => {
                    ctx.log("Conexión cifrada con TLS");
                    stream
                }
                Err(e) => {
                    if let Some(untrusted) = verifier.rejected.lock().unwrap().take() {
                        return Err(untrusted);
                    }
                    return Err(match e {
                        FtpError::UnexpectedResponse(r) => AppError::other(format!(
                            "El servidor no admite FTPS explícito: {r}. Prueba con otro protocolo."
                        )),
                        e => ftp_error(e),
                    });
                }
            }
        };

        // Tras un NAT muchos servidores anuncian una IP interna: se usa siempre la de la conexión.
        let mut stream = stream.passive_stream_builder(|address| {
            Box::pin(async move {
                let timed_out = || FtpError::ConnectionError(std::io::ErrorKind::TimedOut.into());
                tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
                    .await
                    .map_err(|_| timed_out())?
                    .map_err(FtpError::ConnectionError)
            })
        });
        stream.set_passive_nat_workaround(true);
        if stream.get_ref().await.peer_addr().is_ok_and(|a| a.is_ipv6()) {
            stream.set_mode(Mode::ExtendedPassive);
        }
        stream.set_encoding(NameEncoding(ctx.clone())).await;
        if let Some(welcome) = stream.get_welcome_msg() {
            ctx.log(format!("Servidor: {}", welcome.trim()));
        }

        stream
            .login(params.user.as_str(), params.password.as_str())
            .await
            .map_err(|e| match e {
                FtpError::UnexpectedResponse(r) if r.status == Status::NotLoggedIn => AppError::Auth {
                    message: format!("El servidor no acepta el usuario o la contraseña: {r}"),
                },
                e => ftp_error(e),
            })?;

        if params.protocol == Protocol::FtpsImplicit {
            // suppaftp solo pide cifrar los datos en el modo explícito. Los servidores que ya
            // los cifran por defecto pueden rechazar la orden sin consecuencias.
            for command in ["PBSZ 0", "PROT P"] {
                match stream.custom_command(command, &[Status::CommandOk]).await {
                    Ok(_) | Err(FtpError::UnexpectedResponse(_)) => {}
                    Err(e) => return Err(ftp_error(e)),
                }
            }
        }

        let features = stream.feat().await.unwrap_or_default();
        let has = |name: &str| features.keys().any(|k| k.eq_ignore_ascii_case(name));
        let has_mlsd = has("MLST") || has("MLSD");
        if has("UTF8") {
            // Algunos servidores ya lo tienen activo y responden con un error inofensivo.
            let _ = stream.opts("UTF8", Some("ON")).await;
        }
        stream.transfer_type(FileType::Binary).await.map_err(ftp_error)?;
        ctx.log("Sesión iniciada");
        Ok(Self { stream, has_mlsd })
    }

    async fn read_listing(&mut self) -> Result<Vec<Entry>> {
        if self.has_mlsd {
            match self.stream.mlsd(None).await {
                Ok(lines) => {
                    return Ok(lines.iter().filter_map(|l| parse_line(l, ListParser::parse_mlsd)).collect())
                }
                // Hay servidores que lo anuncian y luego no lo admiten.
                Err(FtpError::UnexpectedResponse(r))
                    if matches!(r.status, Status::BadCommand | Status::NotImplemented) =>
                {
                    self.has_mlsd = false
                }
                Err(e) => return Err(ftp_error(e)),
            }
        }
        // `-a` muestra los archivos ocultos; los servidores que no lo entienden
        // devuelven una lista vacía o un error, y entonces se pide sin él.
        let lines = match self.stream.list(Some("-a")).await {
            Ok(lines) if !lines.is_empty() => lines,
            Ok(_) | Err(FtpError::UnexpectedResponse(_)) => self.stream.list(None).await.map_err(ftp_error)?,
            Err(e) => return Err(ftp_error(e)),
        };
        Ok(lines
            .iter()
            .filter_map(|l| {
                parse_line(l, |l| ListParser::parse_posix(l).or_else(|_| ListParser::parse_dos(l)))
            })
            .collect())
    }
}

fn parse_line<E>(
    line: &str,
    parse: impl Fn(&str) -> std::result::Result<suppaftp::list::File, E>,
) -> Option<Entry> {
    let file = parse(line).ok()?;
    let name = file.name().to_owned();
    // Un nombre con barra no es un nombre: podría sacar una descarga de su carpeta.
    if matches!(name.as_str(), "" | "." | "..") || name.contains('/') {
        return None;
    }
    let first = line.split_whitespace().next().unwrap_or_default();
    let is_posix = first.len() >= 10 && first.starts_with(['-', 'd', 'l']) && !first.contains('=');
    Some(Entry {
        hidden: name.starts_with('.'),
        name,
        kind: match () {
            _ if file.is_directory() => EntryKind::Dir,
            _ if file.is_symlink() => EntryKind::Link,
            _ => EntryKind::File,
        },
        is_link: file.is_symlink(),
        size: file.size() as u64,
        modified: millis(file.modified()),
        permissions: is_posix.then(|| first[1..10].to_owned()),
    })
}

#[async_trait]
impl RemoteClient for FtpClient {
    async fn home(&mut self) -> Result<String> {
        self.stream.pwd().await.map_err(ftp_error)
    }

    async fn list(&mut self, path: &str) -> Result<(String, Vec<Entry>)> {
        // Entrar en la carpeta y listar sin ruta evita los fallos con espacios y guiones.
        self.stream.cwd(path).await.map_err(ftp_error)?;
        let real = self.stream.pwd().await.unwrap_or_else(|_| path.to_owned());
        Ok((real, self.read_listing().await?))
    }

    async fn mkdir(&mut self, path: &str) -> Result<()> {
        self.stream.mkdir(path).await.map_err(ftp_error)
    }

    async fn remove_file(&mut self, path: &str) -> Result<()> {
        self.stream.rm(path).await.map_err(ftp_error)
    }

    async fn download(&mut self, remote: &str, local: &Path, progress: Progress<'_>) -> Result<u64> {
        let expected = self.stream.size(remote).await.ok().map(|s| s as u64);
        let mut file = tokio::fs::File::create(local).await.map_err(|e| local_error(local, e))?;
        let mut data = self.stream.retr_as_stream(remote).await.map_err(ftp_error)?;
        let received = std::sync::atomic::AtomicU64::new(0);
        let count = |n: u64| {
            received.fetch_add(n, Ordering::Relaxed);
            progress(n);
        };
        match copy(&mut data, &mut file, &count).await {
            Ok(_) => {}
            // Bastantes servidores FTPS cierran sin despedirse. La respuesta final y el
            // tamaño dicen si el archivo ha llegado entero.
            Err(CopyError::Read(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {}
            Err(e) => return Err(download_error(local, e)),
        }
        with_stall(data.finish()).await?;
        file.flush().await.map_err(|e| local_error(local, e))?;
        let total = received.into_inner();
        match expected {
            Some(size) if size != total => Err(AppError::lost(format!(
                "La descarga ha quedado incompleta: han llegado {total} de {size} bytes."
            ))),
            _ => Ok(total),
        }
    }

    async fn upload(&mut self, local: &Path, remote: &str, progress: Progress<'_>) -> Result<u64> {
        let mut file = tokio::fs::File::open(local).await.map_err(|e| local_error(local, e))?;
        let mut data = self.stream.put_with_stream(remote).await.map_err(ftp_error)?;
        match copy(&mut file, &mut data, progress).await {
            Ok(total) => {
                with_stall(data.finish()).await?;
                Ok(total)
            }
            Err(CopyError::Write(e)) => {
                // Si el servidor corta (cuota, disco lleno), su respuesta explica el motivo.
                match tokio::time::timeout(Duration::from_secs(5), data.finish()).await {
                    Ok(Err(FtpError::UnexpectedResponse(r))) => {
                        Err(ftp_error(FtpError::UnexpectedResponse(r)))
                    }
                    _ => Err(network_error(e)),
                }
            }
            Err(e) => Err(upload_error(local, e)),
        }
    }

    async fn quit(&mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.stream.quit()).await;
    }
}

async fn with_stall<F: std::future::Future<Output = suppaftp::FtpResult<()>>>(finish: F) -> Result<()> {
    tokio::time::timeout(STALL_TIMEOUT, finish)
        .await
        .map_err(|_| network_error(std::io::ErrorKind::TimedOut.into()))?
        .map_err(ftp_error)
}

fn ftp_error(error: FtpError) -> AppError {
    match error {
        FtpError::ConnectionError(e) => network_error(e),
        FtpError::SecureError(e) => AppError::lost(format!("Ha fallado el cifrado TLS: {e}")),
        FtpError::UnexpectedResponse(r) if r.status == Status::NotAvailable => {
            AppError::lost(format!("El servidor ha cerrado la conexión: {r}"))
        }
        FtpError::UnexpectedResponse(r) => AppError::other(format!("El servidor responde: {r}")),
        FtpError::BadResponse => AppError::lost("El servidor ha enviado una respuesta que no es de FTP."),
        e => AppError::other(e.to_string()),
    }
}

/// UTF-8 y, si el servidor envía nombres que no lo son, Windows-1252 desde ese momento.
struct NameEncoding(Context);

impl std::fmt::Debug for NameEncoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NameEncoding")
    }
}

impl Encoding for NameEncoding {
    fn decode(&self, bytes: &[u8]) -> String {
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => {
                self.0.legacy_names.store(true, Ordering::Relaxed);
                encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned()
            }
        }
    }

    fn encode(&self, text: &str) -> std::io::Result<Vec<u8>> {
        if !self.0.legacy() {
            return Ok(text.as_bytes().to_vec());
        }
        match encoding_rs::WINDOWS_1252.encode(text) {
            (bytes, _, false) => Ok(bytes.into_owned()),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "el servidor no admite algún carácter del nombre",
            )),
        }
    }
}

#[allow(deprecated)] // `ring` compila en Windows sin herramientas añadidas, al contrario que aws-lc.
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Acepta los certificados que valida Windows y los que el usuario ha confirmado a mano.
#[derive(Debug)]
struct PinningVerifier {
    platform: rustls_platform_verifier::Verifier,
    host: String,
    accepted: Option<String>,
    rejected: Mutex<Option<AppError>>,
}

impl PinningVerifier {
    fn new(ctx: &Context) -> Result<Self> {
        Ok(Self {
            platform: rustls_platform_verifier::Verifier::new(crypto_provider())
                .map_err(|e| AppError::other(e.to_string()))?,
            host: ctx.params.host.clone(),
            accepted: ctx.trust.get(&ctx.trust_key()),
            rejected: Mutex::default(),
        })
    }
}

fn sha256_fingerprint(der: &[u8]) -> String {
    let hex: Vec<String> = Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect();
    hex.join(":")
}

impl ServerCertVerifier for PinningVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let error = match self.platform.verify_server_cert(end_entity, intermediates, server_name, ocsp, now) {
            Ok(verified) => return Ok(verified),
            Err(e) => e,
        };
        let fingerprint = sha256_fingerprint(end_entity);
        if self.accepted.as_deref() == Some(&fingerprint) {
            return Ok(ServerCertVerified::assertion());
        }
        *self.rejected.lock().unwrap() = Some(AppError::Untrusted {
            subject: TrustSubject::Certificate,
            host: self.host.clone(),
            fingerprint,
            previous: self.accepted.clone(),
            detail: describe_certificate_error(&error),
        });
        Err(error)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.platform.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.platform.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.platform.supported_verify_schemes()
    }
}

fn describe_certificate_error(error: &rustls::Error) -> String {
    use rustls::CertificateError::*;
    match error {
        rustls::Error::InvalidCertificate(e) => match e {
            Expired | ExpiredContext { .. } => "El certificado ha caducado.".into(),
            NotValidYet | NotValidYetContext { .. } => "El certificado todavía no es válido.".into(),
            NotValidForName | NotValidForNameContext { .. } => {
                "El certificado se emitió para otro nombre de servidor.".into()
            }
            UnknownIssuer => "Lo ha emitido una entidad que Windows no reconoce, o el propio servidor.".into(),
            Revoked => "El certificado ha sido revocado.".into(),
            e => format!("Windows no puede validar el certificado: {e}"),
        },
        e => format!("Windows no puede validar el certificado: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posix(line: &str) -> Option<Entry> {
        parse_line(line, ListParser::parse_posix)
    }

    #[test]
    fn lists_posix_lines() {
        let dir = posix("drwxr-xr-x    2 1000     1000         4096 Nov 05  2024 Año nuevo").unwrap();
        assert_eq!((dir.name.as_str(), dir.kind), ("Año nuevo", EntryKind::Dir));
        assert_eq!(dir.permissions.as_deref(), Some("rwxr-xr-x"));
        let link = posix("lrwxrwxrwx    1 0        0               7 Nov 05  2024 www -> /srv/www").unwrap();
        assert_eq!((link.name.as_str(), link.kind), ("www", EntryKind::Link));
    }

    #[test]
    fn ignores_totals_and_names_that_escape() {
        assert!(posix("total 24").is_none());
        assert!(posix("drwxr-xr-x    2 0        0            4096 Nov 05  2024 ..").is_none());
        assert!(parse_line("type=file;size=1;modify=20240101000000; ../../x", ListParser::parse_mlsd).is_none());
    }

}
