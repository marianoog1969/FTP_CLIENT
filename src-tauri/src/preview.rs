//! Vista previa de imágenes y textos, sin abrir otro programa.

use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;

use crate::{
    engine::join,
    error::{local_error, AppError, Result},
    session::{timed, Session},
};

const MAX_IMAGE: u64 = 25 << 20;
const MAX_TEXT: u64 = 1 << 20;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Preview {
    /// Dirección `data:` con la imagen.
    Image { url: String },
    /// `cut`: solo es el principio.
    Text { text: String, cut: bool },
    /// No es ni una cosa ni la otra.
    Unknown,
}

fn image_type(name: &str) -> Option<&'static str> {
    let extension = Path::new(name).extension()?.to_string_lossy().to_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

fn too_big() -> AppError {
    AppError::other("Es demasiado grande para la vista previa.")
}

pub fn local(path: &Path, name: &str) -> Result<Preview> {
    let failed = |e| local_error(path, e);
    let file = std::fs::File::open(path).map_err(failed)?;
    let size = file.metadata().map_err(failed)?.len();
    let limit = if image_type(name).is_some() { MAX_IMAGE } else { MAX_TEXT };
    if size > limit && image_type(name).is_some() {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).map_err(failed)?;
    Ok(show(name, &bytes, size > limit))
}

/// Baja el archivo a una copia que se borra enseguida. Del servidor no se puede traer solo el principio
/// sin cortar la conexión, así que los textos muy largos no se enseñan.
pub async fn remote(session: &Session, dir: &str, name: &str, temp: &Path) -> Result<Preview> {
    static COUNT: AtomicU64 = AtomicU64::new(1);
    let path = join(dir, name);
    let limit = if image_type(name).is_some() { MAX_IMAGE } else { MAX_TEXT };
    std::fs::create_dir_all(temp).map_err(|e| local_error(temp, e))?;
    let number = COUNT.fetch_add(1, Ordering::Relaxed);
    let copy = Copy(temp.join(format!("vista-{}-{number}", std::process::id())));
    let mut lease = session.browse().await?;
    let work = async {
        let client = lease.client();
        if timed(client.stat(&path)).await?.is_some_and(|s| s.size > limit) {
            return Err(too_big());
        }
        client.download(&path, &copy.0, 0, &|_| {}).await
    };
    let result = work.await;
    lease.finish(result)?;
    local(&copy.0, name)
}

struct Copy(PathBuf);

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn show(name: &str, bytes: &[u8], cut: bool) -> Preview {
    if let Some(kind) = image_type(name) {
        return Preview::Image { url: format!("data:{kind};base64,{}", STANDARD.encode(bytes)) };
    }
    match text(bytes, cut) {
        Some(text) => Preview::Text { text, cut },
        None => Preview::Unknown,
    }
}

fn text(bytes: &[u8], cut: bool) -> Option<String> {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return Some(encoding.decode(bytes).0.into_owned());
    }
    if bytes.contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        // El corte puede haber partido la última letra.
        Err(e) if cut && bytes.len() - e.valid_up_to() < 4 => {
            Some(String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned())
        }
        Err(_) => Some(encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_texts_images_and_the_rest() {
        let shown = |name, bytes: &[u8]| show(name, bytes, false);
        let text = |t: &str| Preview::Text { text: t.into(), cut: false };
        assert_eq!(shown("a.txt", "año".as_bytes()), text("año"));
        assert_eq!(shown("a.txt", b"a\xf1o"), text("año"));
        assert_eq!(shown("a.txt", b"\xff\xfea\0"), text("a"));
        assert_eq!(shown("a.exe", b"MZ\0\0"), Preview::Unknown);
        assert_eq!(shown("a.PNG", b"abc"), Preview::Image { url: "data:image/png;base64,YWJj".into() });
        assert_eq!(show("a.txt", b"hola\xc3", true), Preview::Text { text: "hola".into(), cut: true });
    }
}
