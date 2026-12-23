//! Actualización del programa: baja el .exe de la última versión publicada en GitHub y sustituye al
//! que está en marcha.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig};

use crate::error::{local_error, AppError, Result};

const LATEST: &str = "https://api.github.com/repos/marianoog1969/FTP_CLIENT/releases/latest";
/// De aquí salen los archivos de las versiones del proyecto. No se baja nada de otro sitio.
const DOWNLOADS: &str = "https://github.com/marianoog1969/ftp_client/releases/download/";
const MAX_SIZE: u64 = 200 << 20;

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// «sha256:…», que calcula GitHub al recibir el archivo.
    digest: Option<String>,
}

#[allow(deprecated)] // `ring`, como en el resto del programa.
fn agent() -> ureq::Agent {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(provider)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent("ClienteFTP")
        .build()
        .new_agent()
}

fn offline(error: ureq::Error) -> AppError {
    AppError::other(format!("No se ha podido bajar la versión nueva: {error}"))
}

/// Números de una versión, con o sin la «v» delante.
fn numbers(version: &str) -> [u32; 3] {
    let mut parts = version.trim_start_matches(|c: char| !c.is_ascii_digit()).split(['.', '-']);
    std::array::from_fn(|_| parts.next().and_then(|p| p.parse().ok()).unwrap_or(0))
}

/// El .exe de una versión, comprobando que sea más reciente y que venga del proyecto.
fn pick(release: &Release, current: &str) -> Result<(Asset, [u8; 32])> {
    if numbers(&release.tag_name) <= numbers(current) {
        return Err(AppError::other("Ya tienes la última versión."));
    }
    let asset = release.assets.iter().find(|a| a.name.to_lowercase().ends_with(".exe"));
    let asset = asset.ok_or_else(|| AppError::other("Esa versión no lleva ningún .exe para bajar."))?;
    if !asset.browser_download_url.to_lowercase().starts_with(DOWNLOADS) || asset.size > MAX_SIZE {
        return Err(AppError::other("El archivo de esa versión no es del proyecto."));
    }
    let digest = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).and_then(from_hex);
    let digest = digest.ok_or_else(|| AppError::other("GitHub no da la huella del archivo: bájalo a mano."))?;
    Ok((asset.clone(), digest))
}

fn from_hex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

/// Copia comprobando que lo recibido es exactamente lo que publicó GitHub.
fn receive(from: &mut dyn Read, to: &Path, size: u64, digest: [u8; 32], progress: &dyn Fn(u64)) -> Result<()> {
    let mut file = std::fs::File::create(to).map_err(|e| local_error(to, e))?;
    let (mut hash, mut total, mut buffer) = (Sha256::new(), 0u64, vec![0u8; 64 << 10]);
    let mut first = [0u8; 2];
    loop {
        let read = from
            .read(&mut buffer)
            .map_err(|e| AppError::other(format!("Se ha cortado la descarga: {e}")))?;
        if read == 0 {
            break;
        }
        if total == 0 && read >= 2 {
            first.copy_from_slice(&buffer[..2]);
        }
        total += read as u64;
        if total > size {
            break;
        }
        hash.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(|e| local_error(to, e))?;
        progress(total);
    }
    file.sync_all().map_err(|e| local_error(to, e))?;
    if total != size || hash.finalize().as_slice() != digest || &first != b"MZ" {
        return Err(AppError::other("Lo que se ha bajado no coincide con lo publicado. No se instala."));
    }
    Ok(())
}

fn beside(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    exe.with_file_name(name)
}

/// Pone `new` en el lugar de `exe`. Windows deja cambiar de nombre un programa abierto, pero no borrarlo.
fn replace(exe: &Path, new: &Path) -> Result<()> {
    let old = beside(exe, ".anterior");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| local_error(exe, e))?;
    std::fs::rename(new, exe).map_err(|e| {
        let _ = std::fs::rename(&old, exe);
        local_error(exe, e)
    })
}

/// Baja la última versión y la deja instalada. Empieza a usarse al volver a abrir el programa.
pub fn install(current: &str, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| AppError::other(e.to_string()))?;
    let agent = agent();
    let release: Release = agent
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call()
        .and_then(|mut r| r.body_mut().read_json())
        .map_err(offline)?;
    let (asset, digest) = pick(&release, current)?;
    let new = beside(&exe, ".nuevo");
    let mut response = agent.get(&asset.browser_download_url).call().map_err(offline)?;
    let mut body = response.body_mut().as_reader();
    let result = receive(&mut body, &new, asset.size, digest, &|done| progress(done, asset.size))
        .and_then(|()| replace(&exe, &new));
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

/// Dónde está el programa.
pub fn program() -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(|e| AppError::other(e.to_string()))?;
    // Tras el cambio de nombre, Windows puede dar la ruta del programa anterior.
    Ok(match exe.to_string_lossy().strip_suffix(".anterior") {
        Some(name) => PathBuf::from(name),
        None => exe,
    })
}

/// Abre el programa otra vez. Quien llama tiene que cerrar este.
pub fn relaunch() -> Result<()> {
    let exe = program()?;
    std::process::Command::new(&exe).spawn().map(|_| ()).map_err(|e| local_error(&exe, e))
}

/// Quita la versión anterior, que puede tardar un momento en cerrarse.
pub async fn clean() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = beside(&exe, ".anterior");
    for _ in 0..20 {
        match std::fs::remove_file(&old) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                tokio::time::sleep(Duration::from_millis(500)).await
            }
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, url: &str, digest: Option<&str>) -> Release {
        let asset = Asset {
            name: "cliente-ftp.exe".into(),
            browser_download_url: url.into(),
            size: 4,
            digest: digest.map(Into::into),
        };
        Release { tag_name: tag.into(), assets: vec![asset] }
    }

    #[test]
    fn accepts_only_newer_versions_of_the_project() {
        let good = "https://github.com/marianoog1969/FTP_CLIENT/releases/download/v0.10.0/cliente-ftp.exe";
        let digest = format!("sha256:{}", "ab".repeat(32));
        assert!(pick(&release("v0.10.0", good, Some(&digest)), "0.9.1").is_ok());
        assert!(pick(&release("v0.9.1", good, Some(&digest)), "0.9.1").is_err());
        assert!(pick(&release("v0.10.0", good, None), "0.9.1").is_err());
        assert!(pick(&release("v0.10.0", "https://otro.es/a.exe", Some(&digest)), "0.9.1").is_err());
        let empty = Release { tag_name: "v1".into(), assets: Vec::new() };
        assert!(pick(&empty, "0.9.1").is_err());
    }

    #[test]
    fn checks_what_it_receives_and_replaces_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let (exe, new) = (dir.path().join("a.exe"), dir.path().join("a.exe.nuevo"));
        std::fs::write(&exe, b"viejo").unwrap();
        let data = b"MZ12";
        let digest: [u8; 32] = Sha256::digest(data).into();
        assert!(receive(&mut &data[..], &new, 4, [0; 32], &|_| {}).is_err());
        assert!(receive(&mut &data[..3], &new, 4, digest, &|_| {}).is_err());
        receive(&mut &data[..], &new, 4, digest, &|_| {}).unwrap();
        replace(&exe, &new).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), data);
        assert_eq!(std::fs::read(dir.path().join("a.exe.anterior")).unwrap(), b"viejo");
    }
}
