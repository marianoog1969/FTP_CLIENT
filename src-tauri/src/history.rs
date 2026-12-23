//! Historial de transferencias: una línea de JSON por cada una, al final del archivo.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::{
    error::{local_error, Result},
    queue::{JobView, State},
    transfer::Direction,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    /// Cuándo terminó, en milisegundos desde 1970.
    pub time: i64,
    pub host: String,
    pub direction: Direction,
    pub label: String,
    pub target: String,
    pub state: State,
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub seconds: u64,
    /// Archivos copiados, solo los primeros.
    pub files: Vec<String>,
    pub problems: Vec<String>,
}

const MAX_RECORDS: usize = 5000;
/// Al pasar de aquí se quitan los más antiguos hasta `MAX_RECORDS`.
const TRIM_AT: usize = 6000;
const MAX_PROBLEMS: usize = 20;

pub struct History {
    path: PathBuf,
    /// Cuántos hay, si ya se ha contado.
    count: Mutex<Option<usize>>,
}

impl History {
    pub fn open(path: PathBuf) -> Self {
        Self { path, count: Mutex::default() }
    }

    fn read(&self) -> Vec<Record> {
        let Ok(file) = std::fs::File::open(&self.path) else { return Vec::new() };
        // Una línea a medias, por un cierre de golpe, no estropea las demás.
        BufReader::new(file).lines().map_while(|l| l.ok()).filter_map(|l| serde_json::from_str(&l).ok()).collect()
    }

    /// Del más reciente al más antiguo.
    pub fn list(&self) -> Vec<Record> {
        let _reading = self.count.lock().unwrap();
        let mut all = self.read();
        all.reverse();
        all
    }

    pub fn add(&self, job: &JobView, files: Vec<String>) -> Result<Record> {
        let mut problems: Vec<String> = job.error.iter().chain(&job.problems).cloned().collect();
        problems.truncate(MAX_PROBLEMS);
        let record = Record {
            time: jiff::Timestamp::now().as_millisecond(),
            host: job.host.clone(),
            direction: job.direction,
            label: job.label.clone(),
            target: job.target.clone(),
            state: job.state,
            copied: job.copied,
            skipped: job.skipped,
            failed: job.failed,
            bytes: job.progress.as_ref().map_or(0, |p| p.bytes_done),
            seconds: job.seconds,
            files,
            problems,
        };
        let mut count = self.count.lock().unwrap();
        let known = count.unwrap_or_else(|| self.read().len()) + 1;
        let failed = |e| local_error(&self.path, e);
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let mut line = serde_json::to_string(&record).unwrap_or_default();
        line.push('\n');
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&self.path).map_err(failed)?;
        file.write_all(line.as_bytes()).map_err(failed)?;
        drop(file);
        *count = Some(known);
        if known > TRIM_AT {
            let all = self.read();
            let kept = &all[all.len().saturating_sub(MAX_RECORDS)..];
            let text: String =
                kept.iter().filter_map(|r| serde_json::to_string(r).ok()).map(|l| l + "\n").collect();
            let temp = self.path.with_extension("tmp");
            std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, &self.path)).map_err(failed)?;
            *count = Some(kept.len());
        }
        Ok(record)
    }

    pub fn clear(&self) -> Result<()> {
        let mut count = self.count.lock().unwrap();
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(local_error(&self.path, e)),
            _ => {
                *count = Some(0);
                Ok(())
            }
        }
    }

    /// Lo escribe como CSV para Excel en español: con punto y coma y con marca de UTF-8.
    pub fn export(&self, path: &Path) -> Result<usize> {
        let all = self.list();
        let mut text = String::from("\u{feff}");
        text.push_str(
            "Fecha;Servidor;Sentido;Transferencia;Destino;Resultado;Copiados;Omitidos;Fallidos;Bytes;Segundos;Archivos;Problemas\r\n",
        );
        for r in &all {
            let state = match r.state {
                State::Done if r.failed > 0 => "Con fallos",
                State::Done => "Terminada",
                State::Cancelled => "Cancelada",
                State::Failed => "Detenida",
                _ => "En pausa",
            };
            let fields = [
                local_time(r.time),
                r.host.clone(),
                if r.direction == Direction::Upload { "Subida" } else { "Bajada" }.into(),
                r.label.clone(),
                r.target.clone(),
                state.into(),
                r.copied.to_string(),
                r.skipped.to_string(),
                r.failed.to_string(),
                r.bytes.to_string(),
                r.seconds.to_string(),
                r.files.join(", "),
                r.problems.join(" | "),
            ];
            text.push_str(&fields.map(|f| cell(&f)).join(";"));
            text.push_str("\r\n");
        }
        std::fs::write(path, text).map_err(|e| local_error(path, e))?;
        Ok(all.len())
    }
}

fn local_time(ms: i64) -> String {
    let Ok(time) = jiff::Timestamp::from_millisecond(ms) else { return String::new() };
    time.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%d/%m/%Y %H:%M:%S").to_string()
}

/// Un nombre que empiece por = o parecido lo ejecutaría Excel como una fórmula.
fn cell(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(label: &str) -> JobView {
        JobView {
            id: 1,
            tab: 1,
            host: "ejemplo.es".into(),
            direction: Direction::Upload,
            label: label.into(),
            target: "/www".into(),
            state: State::Done,
            progress: None,
            copied: 2,
            skipped: 0,
            failed: 0,
            problems: Vec::new(),
            error: None,
            seconds: 3,
        }
    }

    #[test]
    fn keeps_the_latest_first_and_exports() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("historial.jsonl");
        let history = History::open(path.clone());
        history.add(&job("uno"), vec!["a.txt".into()]).unwrap();
        // Una línea estropeada se salta.
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{\"ti\n").unwrap();
        let history = History::open(path);
        history.add(&job("=dos;\""), Vec::new()).unwrap();
        let labels: Vec<_> = history.list().into_iter().map(|r| r.label).collect();
        assert_eq!(labels, ["=dos;\"", "uno"]);

        let csv = dir.path().join("h.csv");
        assert_eq!(history.export(&csv).unwrap(), 2);
        let text = std::fs::read_to_string(csv).unwrap();
        assert!(text.contains(";\"'=dos;\"\"\";") && text.contains("\"a.txt\""), "{text}");
        history.clear().unwrap();
        assert!(history.list().is_empty());
    }
}
