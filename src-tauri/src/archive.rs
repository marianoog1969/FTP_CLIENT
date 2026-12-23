//! Archivos ZIP de este equipo.

use std::{
    fs::File,
    io::{BufReader, BufWriter},
    path::{Component, Path, PathBuf},
};

use zip::{write::SimpleFileOptions, CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::{
    error::{local_error, AppError, Result},
    local::{safe_name, set_modified, unique},
};

fn zip_error(path: &Path, error: zip::result::ZipError) -> AppError {
    match error {
        zip::result::ZipError::Io(e) => local_error(path, e),
        e => AppError::other(format!("{}: {e}", path.display())),
    }
}

/// Los ZIP llevan la hora local, sin zona.
fn zip_time(meta: &std::fs::Metadata) -> Option<DateTime> {
    let time = jiff::Timestamp::from_millisecond(crate::local::modified(meta)?).ok()?;
    let t = time.to_zoned_datetime(jiff::tz::TimeZone::system());
    let small = |n: i8| u8::try_from(n).unwrap_or(0);
    let year = u16::try_from(t.year()).ok()?;
    DateTime::from_date_and_time(year, small(t.month()), small(t.day()), small(t.hour()), small(t.minute()), small(t.second()))
        .ok()
}

fn from_zip_time(time: DateTime) -> Option<i64> {
    let small = |n: u8| n as i8;
    jiff::civil::date(time.year() as i16, small(time.month()), small(time.day()))
        .at(small(time.hour()), small(time.minute()), small(time.second()), 0)
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .ok()
        .map(|t| t.timestamp().as_millisecond())
}

/// Comprime unos elementos de `dir`. Devuelve el nombre del ZIP, que es nuevo siempre.
pub fn compress(dir: &Path, names: &[String], name: &str) -> Result<String> {
    let name = if name.to_lowercase().ends_with(".zip") { name.to_owned() } else { format!("{name}.zip") };
    let target = unique(dir.join(name), Path::exists);
    let result = write_zip(dir, names, &target);
    if result.is_err() {
        let _ = std::fs::remove_file(&target);
    }
    result.map(|()| target.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

fn write_zip(dir: &Path, names: &[String], target: &Path) -> Result<()> {
    let file = File::create_new(target).map_err(|e| local_error(target, e))?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let mut pending: Vec<(PathBuf, String)> = names.iter().rev().map(|n| (dir.join(n), n.clone())).collect();
    while let Some((path, name)) = pending.pop() {
        let link = path.symlink_metadata().map_err(|e| local_error(&path, e))?.file_type().is_symlink();
        let meta = std::fs::metadata(&path).map_err(|e| local_error(&path, e))?;
        let mut options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(meta.len() >= u32::MAX as u64);
        if let Some(time) = zip_time(&meta) {
            options = options.last_modified_time(time);
        }
        if meta.is_dir() {
            // Un enlace podría llevar a su propia madre y no acabar nunca.
            if link && name.contains('/') {
                continue;
            }
            zip.add_directory(format!("{name}/"), options).map_err(|e| zip_error(target, e))?;
            for item in std::fs::read_dir(&path).map_err(|e| local_error(&path, e))? {
                let item = item.map_err(|e| local_error(&path, e))?;
                let child = item
                    .file_name()
                    .into_string()
                    .map_err(|_| AppError::other(format!("{}: el nombre no es válido.", item.path().display())))?;
                pending.push((item.path(), format!("{name}/{child}")));
            }
        } else {
            let mut source = File::open(&path).map_err(|e| local_error(&path, e))?;
            zip.start_file(name, options).map_err(|e| zip_error(target, e))?;
            std::io::copy(&mut source, &mut zip).map_err(|e| local_error(&path, e))?;
        }
    }
    let mut inner = zip.finish().map_err(|e| zip_error(target, e))?;
    std::io::Write::flush(&mut inner).map_err(|e| local_error(target, e))
}

/// Descomprime en una carpeta nueva junto al ZIP y con su nombre. Devuelve cómo se llama.
pub fn extract(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|e| local_error(path, e))?;
    let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|e| zip_error(path, e))?;
    let folder = unique(path.with_extension(""), Path::exists);
    std::fs::create_dir(&folder).map_err(|e| local_error(&folder, e))?;
    match extract_into(&mut zip, path, &folder) {
        Ok(()) => Ok(folder.file_name().unwrap_or_default().to_string_lossy().into_owned()),
        Err(e) => {
            // La carpeta se acaba de crear aquí: solo contiene lo extraído.
            let _ = std::fs::remove_dir_all(&folder);
            Err(e)
        }
    }
}

fn extract_into(zip: &mut ZipArchive<BufReader<File>>, path: &Path, folder: &Path) -> Result<()> {
    for i in 0..zip.len() {
        let mut item = zip.by_index(i).map_err(|e| match e {
            zip::result::ZipError::UnsupportedArchive(text) if text.contains("assword") => {
                AppError::other("El ZIP está protegido con contraseña. Ábrelo con otro programa.")
            }
            e => zip_error(path, e),
        })?;
        // `enclosed_name` rechaza las rutas que se salen de la carpeta; los nombres se adaptan a Windows.
        let Some(relative) = item.enclosed_name() else {
            return Err(AppError::other(format!("{}: contiene una ruta que se sale de su carpeta.", path.display())));
        };
        let parts = relative.components().filter_map(|c| match c {
            Component::Normal(part) => Some(safe_name(&part.to_string_lossy())),
            _ => None,
        });
        let target = parts.fold(folder.to_path_buf(), |at, part| at.join(part));
        if item.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| local_error(&target, e))?;
            continue;
        }
        if item.is_symlink() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| local_error(parent, e))?;
        }
        // Dos nombres pueden diferenciarse solo en las mayúsculas.
        let target = unique(target, Path::exists);
        let mut file = File::create_new(&target).map_err(|e| local_error(&target, e))?;
        std::io::copy(&mut item, &mut file).map_err(|e| local_error(&target, e))?;
        let modified = item.last_modified().and_then(from_zip_time);
        drop(file);
        if let Some(modified) = modified {
            set_modified(&target, modified);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn compresses_and_extracts() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        std::fs::create_dir_all(base.join("Año").join("vacía")).unwrap();
        std::fs::write(base.join("Año").join("ñ.txt"), b"hola").unwrap();
        std::fs::write(base.join("a.bin"), vec![7u8; 300_000]).unwrap();
        set_modified(&base.join("a.bin"), 1_700_000_000_000);
        let names = ["Año".to_owned(), "a.bin".to_owned()];
        assert_eq!(compress(base, &names, "copia").unwrap(), "copia.zip");
        assert_eq!(compress(base, &names, "copia.zip").unwrap(), "copia (2).zip");
        assert!(base.join("copia.zip").metadata().unwrap().len() < 10_000);

        assert_eq!(extract(&base.join("copia.zip")).unwrap(), "copia");
        let out = base.join("copia");
        assert_eq!(std::fs::read(out.join("Año").join("ñ.txt")).unwrap(), b"hola");
        assert!(out.join("Año").join("vacía").is_dir());
        let meta = out.join("a.bin").metadata().unwrap();
        assert_eq!((meta.len(), crate::local::modified(&meta)), (300_000, Some(1_700_000_000_000)));
        assert_eq!(extract(&base.join("copia.zip")).unwrap(), "copia (2)");
    }

    #[test]
    fn does_not_write_outside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("malo.zip");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("../fuera.txt", SimpleFileOptions::default()).unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();
        let _ = extract(&path);
        assert!(!dir.path().join("fuera.txt").exists());
    }
}
