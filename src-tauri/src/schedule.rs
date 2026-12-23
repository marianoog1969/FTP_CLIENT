//! Sincronizaciones programadas: cuándo tocan y cómo fueron. Las hace la ventana si está abierta y, si
//! no, el Programador de tareas de Windows abre el programa sin ella (véase background.rs).

use std::{
    collections::HashSet,
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use jiff::{civil, tz::TimeZone, Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::{
    error::{AppError, Result},
    store,
    sync::{Comparison, Mode, Reason},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum When {
    Every { minutes: u32 },
    /// `days`: 1 es lunes y 7, domingo. `time` es «HH:MM».
    Daily { time: String, days: Vec<i8> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    /// Vacío en una nueva.
    pub id: String,
    pub name: String,
    /// Sitio guardado con el que se conecta.
    pub site: String,
    pub local_dir: PathBuf,
    pub remote_dir: String,
    pub mode: Mode,
    /// Borra también lo que sobra en el destino.
    pub delete_extra: bool,
    pub when: When,
    pub enabled: bool,
    /// Desde cuándo cuenta: el momento en que se guardó o se hizo por última vez.
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub last: Option<Last>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Last {
    pub time: i64,
    pub ok: bool,
    pub text: String,
}

/// Una tarea con la próxima vez que toca.
#[derive(Debug, Clone, Serialize)]
pub struct TaskView {
    #[serde(flatten)]
    pub task: Task,
    pub next: Option<i64>,
    pub running: bool,
}

pub fn parse_time(text: &str) -> Option<civil::Time> {
    let (hour, minute) = text.split_once(':')?;
    civil::Time::new(hour.parse().ok()?, minute.parse().ok()?, 0, 0).ok()
}

impl When {
    fn check(&self) -> Result<()> {
        match self {
            Self::Every { minutes } if *minutes < 5 => Err(AppError::other("Lo mínimo son 5 minutos.")),
            Self::Daily { time, .. } if parse_time(time).is_none() => Err(AppError::other("Esa hora no es válida.")),
            Self::Daily { days, .. } if !days.iter().any(|d| (1..=7).contains(d)) => {
                Err(AppError::other("Elige al menos un día."))
            }
            _ => Ok(()),
        }
    }

    /// Primera vez que toca después de `since`.
    pub fn after(&self, since: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        match self {
            Self::Every { minutes } => since.checked_add(i64::from(*minutes).minutes()).ok(),
            Self::Daily { time, days } => {
                let time = parse_time(time)?;
                let first = since.to_zoned_datetime(zone.clone()).date();
                (0..=8).find_map(|ahead| {
                    let day = first.checked_add(ahead.days()).ok()?;
                    let at = day.to_datetime(time).to_zoned_datetime(zone.clone()).ok()?.timestamp();
                    (days.contains(&day.weekday().to_monday_one_offset()) && at > since).then_some(at)
                })
            }
        }
    }

    /// Desde cuándo cuenta la próxima vez, tras hacerla en `now`. Las que van cada cierto tiempo no se
    /// desplazan con lo que tarda cada una: Windows las lanza siempre a la misma distancia.
    fn restart(&self, since: i64, now: i64) -> i64 {
        match self {
            Self::Every { minutes } => {
                let step = i64::from(*minutes).max(1) * 60_000;
                now - (now - since).rem_euclid(step)
            }
            Self::Daily { .. } => now,
        }
    }
}

impl Task {
    pub fn next(&self, zone: &TimeZone) -> Option<Timestamp> {
        if !self.enabled {
            return None;
        }
        self.when.after(Timestamp::from_millisecond(self.since).ok()?, zone)
    }
}

/// Lo que se aplica sin preguntar a nadie, y un aviso si hay algo que se ha dejado sin hacer. Nunca se
/// pisa una versión más reciente. Si el origen está vacío no se borra nada: es más fácil que sea una
/// carpeta equivocada o un disco sin conectar.
pub fn choose(found: &Comparison, delete_extra: bool) -> (Vec<usize>, Option<String>) {
    let extra = found.items.iter().filter(|i| i.reason == Reason::Extra).count();
    let newer = found.items.iter().filter(|i| i.reason == Reason::TargetNewer).count();
    let empty = extra > 0 && extra == found.items.len() && found.same == 0;
    let chosen = found.items.iter().enumerate().filter(|(_, item)| match item.reason {
        Reason::TargetNewer => false,
        Reason::Extra => delete_extra && !empty,
        _ => true,
    });
    let mut notes = Vec::new();
    if delete_extra && empty {
        notes.push("no se ha borrado nada porque el origen está vacío".to_owned());
    }
    if newer > 0 {
        notes.push(format!("{newer} sin copiar porque el destino es más reciente"));
    }
    if !found.ignored.is_empty() {
        notes.push(format!("{} que no se pueden comparar", found.ignored.len()));
    }
    (chosen.map(|(i, _)| i).collect(), (!notes.is_empty()).then(|| notes.join("; ")))
}

/// Quién hace las sincronizaciones: solo una copia del programa a la vez, con ventana o sin ella. Si se
/// cierra de golpe, Windows libera el turno.
pub struct Turn {
    path: PathBuf,
    held: Mutex<Option<File>>,
}

impl Turn {
    pub fn new(data: &Path) -> Self {
        Self { path: data.join("turno.lock"), held: Mutex::default() }
    }

    /// Lo toma si está libre. Falso si lo tiene otra copia del programa.
    pub fn take(&self) -> bool {
        let mut held = self.held.lock().unwrap();
        if held.is_some() {
            return true;
        }
        let dir = self.path.parent().map(std::fs::create_dir_all);
        let file = File::options().create(true).truncate(false).write(true).open(&self.path);
        let (Some(Ok(())), Ok(file)) = (dir, file) else { return true };
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => false,
            _ => {
                *held = Some(file);
                true
            }
        }
    }
}

/// Las tareas están siempre en el archivo, porque las cambia también quien las hace sin ventana.
pub struct Schedule {
    path: PathBuf,
    running: Mutex<HashSet<String>>,
}

impl Schedule {
    pub fn open(path: PathBuf) -> Self {
        Self { path, running: Mutex::default() }
    }

    pub fn all(&self) -> Vec<Task> {
        let _lock = store::lock(&self.path);
        store::load(&self.path).unwrap_or_default()
    }

    pub fn list(&self) -> Vec<TaskView> {
        let zone = TimeZone::system();
        let running = self.running.lock().unwrap().clone();
        self.all()
            .into_iter()
            .map(|task| TaskView {
                next: task.next(&zone).map(|t| t.as_millisecond()),
                running: running.contains(&task.id),
                task,
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Task> {
        self.all().into_iter().find(|t| t.id == id)
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Task>)) -> Result<()> {
        let _lock = store::lock(&self.path);
        let mut all = store::load(&self.path).unwrap_or_default();
        change(&mut all);
        store::save(&self.path, &all)
    }

    pub fn save(&self, mut task: Task) -> Result<()> {
        task.when.check()?;
        task.name = task.name.trim().to_owned();
        if task.name.is_empty() || task.site.is_empty() {
            return Err(AppError::other("Escribe un nombre y elige el sitio."));
        }
        if !task.local_dir.is_absolute() || !task.remote_dir.starts_with('/') {
            return Err(AppError::other("Escribe las dos carpetas con su ruta completa."));
        }
        let now = Timestamp::now().as_millisecond();
        if task.id.is_empty() {
            task.id = format!("{now:x}");
        }
        // La hora cuenta desde ahora: guardar un cambio no la adelanta.
        task.since = now;
        self.change(|all| match all.iter().position(|t| t.id == task.id) {
            Some(i) => {
                task.last = all[i].last.clone();
                all[i] = task;
            }
            None => {
                task.last = None;
                all.push(task);
            }
        })
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.change(|all| all.retain(|t| t.id != id))
    }

    /// Las que ya tocan y no están en marcha.
    pub fn due(&self) -> Vec<Task> {
        self.due_at(&ZonedDateTime::now())
    }

    fn due_at(&self, now: &ZonedDateTime) -> Vec<Task> {
        let running = self.running.lock().unwrap();
        let ready = |t: &&Task| {
            !running.contains(&t.id) && t.next(now.time_zone()).is_some_and(|at| at <= now.timestamp())
        };
        self.all().iter().filter(ready).cloned().collect()
    }

    /// Hay alguna, sin contar las de `except`, a la que le falta menos de `ahead`.
    pub fn soon(&self, ahead: Duration, except: &HashSet<String>) -> bool {
        let limit = Timestamp::now().as_millisecond() + ahead.as_millis() as i64;
        let zone = TimeZone::system();
        let all = self.all();
        let mut waiting = all.iter().filter(|t| !except.contains(&t.id));
        waiting.any(|t| t.next(&zone).is_some_and(|at| at.as_millisecond() <= limit))
    }

    /// Falso si ya estaba en marcha.
    pub fn begin(&self, id: &str) -> bool {
        self.running.lock().unwrap().insert(id.to_owned())
    }

    pub fn finish(&self, id: &str, result: std::result::Result<String, String>) {
        let now = Timestamp::now().as_millisecond();
        let (ok, text) = match result {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        };
        let _ = self.change(|all| {
            if let Some(task) = all.iter_mut().find(|t| t.id == id) {
                task.since = task.when.restart(task.since, now);
                task.last = Some(Last { time: now, ok, text });
            }
        });
        self.running.lock().unwrap().remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_it_is_due() {
        // Un miércoles, en Madrid.
        let madrid = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        let now = civil::date(2026, 12, 23).at(14, 0, 0, 0).to_zoned_datetime(madrid).unwrap();
        let zone = now.time_zone();
        let next = |when: When, since: &ZonedDateTime| {
            when.after(since.timestamp(), zone).unwrap().to_zoned_datetime(zone.clone()).strftime("%d %H:%M").to_string()
        };
        let daily = |time: &str, days: &[i8]| When::Daily { time: time.into(), days: days.to_vec() };
        assert_eq!(next(When::Every { minutes: 90 }, &now), "23 15:30");
        assert_eq!(next(daily("18:30", &[1, 2, 3, 4, 5]), &now), "23 18:30");
        assert_eq!(next(daily("08:00", &[1, 2, 3, 4, 5]), &now), "24 08:00");
        assert_eq!(next(daily("08:00", &[1]), &now), "28 08:00");
        assert_eq!(next(daily("08:00", &[3]), &now), "30 08:00");
        assert!(daily("25:00", &[1]).check().is_err() && daily("8:00", &[]).check().is_err());
        assert!(When::Every { minutes: 1 }.check().is_err());
    }

    #[test]
    fn repeats_without_drifting() {
        let minute = 60_000;
        let every = When::Every { minutes: 60 };
        // Tocaba a los 60 y ha acabado a los 63: la siguiente es a los 120.
        assert_eq!(every.restart(0, 63 * minute), 60 * minute);
        // Hacerla a mano antes de hora no cambia la próxima.
        assert_eq!(every.restart(0, 20 * minute), 0);
        assert_eq!(every.restart(0, 200 * minute), 180 * minute);
        assert_eq!(When::Daily { time: "20:00".into(), days: vec![1] }.restart(0, 5), 5);
    }

    #[test]
    fn only_one_copy_has_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let (window, background) = (Turn::new(dir.path()), Turn::new(dir.path()));
        assert!(window.take() && window.take() && !background.take());
        drop(window);
        assert!(background.take());
    }

    #[test]
    fn runs_once_what_was_missed() {
        let dir = tempfile::tempdir().unwrap();
        let schedule = Schedule::open(dir.path().join("programadas.json"));
        let task = Task {
            id: String::new(),
            name: "Copia".into(),
            site: "1".into(),
            local_dir: dir.path().into(),
            remote_dir: "/www".into(),
            mode: Mode::Upload,
            delete_extra: false,
            when: When::Every { minutes: 60 },
            enabled: true,
            since: 0,
            last: None,
        };
        schedule.save(task).unwrap();
        assert!(schedule.due().is_empty());
        let later = ZonedDateTime::now().checked_add(jiff::Span::new().hours(50)).unwrap();
        let due = schedule.due_at(&later);
        assert_eq!(due.len(), 1);
        assert!(schedule.begin(&due[0].id) && !schedule.begin(&due[0].id));
        assert!(schedule.due_at(&later).is_empty());
        schedule.finish(&due[0].id, Ok("Todo estaba igual".into()));
        assert!(schedule.due().is_empty());
        let again = Schedule::open(dir.path().join("programadas.json"));
        assert!(again.list()[0].task.last.as_ref().unwrap().ok);
        // Lo que cambia una copia del programa lo ve la otra.
        again.delete(&due[0].id).unwrap();
        assert!(schedule.list().is_empty());
    }
}
