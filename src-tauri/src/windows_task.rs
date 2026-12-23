//! Encargo al Programador de tareas de Windows para que abra el programa, sin ventana, a la hora de cada
//! sincronización. Es uno solo para todas y lo registra el propio usuario, sin permisos de administrador.
//! Funciona mientras ese usuario tenga la sesión iniciada, aunque esté bloqueada.

use std::{collections::BTreeSet, path::Path};

use jiff::{tz::TimeZone, Timestamp};

use crate::{
    background::FLAG,
    error::Result,
    schedule::{Task, When},
    update,
};

/// Los que admite Windows en un encargo. Al abrirse, el programa hace todas las que toquen.
const MAX_TRIGGERS: usize = 48;
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Deja el encargo como piden las tareas, o lo quita si no hay ninguna activa.
pub fn update(tasks: &[Task]) -> Result<()> {
    let triggers = triggers(tasks, Timestamp::now(), &TimeZone::system());
    if triggers.is_empty() {
        return platform::remove();
    }
    platform::register(&definition(&triggers, &update::program()?))
}

fn triggers(tasks: &[Task], now: Timestamp, zone: &TimeZone) -> Vec<String> {
    let one = |task: &Task| {
        Some(match &task.when {
            When::Every { minutes } => {
                // En hora universal y redondeada hacia arriba, para no llegar antes de tiempo.
                let first = task.next(zone)?.as_millisecond();
                let first = Timestamp::from_second(first.div_euclid(1000) + 1).ok()?;
                format!(
                    "<TimeTrigger><Repetition><Interval>PT{minutes}M</Interval></Repetition>\
                     <StartBoundary>{}</StartBoundary><Enabled>true</Enabled></TimeTrigger>",
                    first.strftime("%Y-%m-%dT%H:%M:%SZ")
                )
            }
            When::Daily { days, .. } => {
                let first = task.when.after(now, zone)?.to_zoned_datetime(zone.clone());
                let days: String = (1..=7i8)
                    .zip(DAYS)
                    .filter(|(day, _)| days.contains(day))
                    .map(|(_, name)| format!("<{name} />"))
                    .collect();
                format!(
                    "<CalendarTrigger><StartBoundary>{}</StartBoundary><Enabled>true</Enabled>\
                     <ScheduleByWeek><DaysOfWeek>{days}</DaysOfWeek><WeeksInterval>1</WeeksInterval>\
                     </ScheduleByWeek></CalendarTrigger>",
                    first.strftime("%Y-%m-%dT%H:%M:%S")
                )
            }
        })
    };
    let all: BTreeSet<String> = tasks.iter().filter(|t| t.enabled).filter_map(one).collect();
    all.into_iter().take(MAX_TRIGGERS).collect()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn definition(triggers: &[String], exe: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Hace las sincronizaciones programadas de Cliente FTP cuando está cerrado. Se cambia desde el propio programa.</Description>
  </RegistrationInfo>
  <Triggers>{}</Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <Enabled>true</Enabled>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      <Arguments>{FLAG}</Arguments>
    </Exec>
  </Actions>
</Task>"#,
        triggers.concat(),
        escape(&exe.to_string_lossy()),
    )
}

#[cfg(windows)]
mod platform {
    use windows::{
        core::{BSTR, HRESULT},
        Win32::System::{
            Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED},
            TaskScheduler::{
                ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
            },
            Variant::VARIANT,
        },
    };

    use crate::error::{AppError, Result};

    const NOT_FOUND: HRESULT = HRESULT(0x8007_0002_u32 as i32);
    const DENIED: HRESULT = HRESULT(0x8007_0005_u32 as i32);

    /// Los nombres son comunes a todo el equipo: lleva el del usuario para no chocar con los demás.
    fn name() -> BSTR {
        let var = |name| std::env::var(name).unwrap_or_default();
        let user = format!("{} {}", var("USERDOMAIN"), var("USERNAME"));
        let user = user.trim().replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
        BSTR::from(format!("Cliente FTP - {user}"))
    }

    fn failure(error: windows::core::Error) -> AppError {
        AppError::other(match error.code() {
            DENIED => "Windows no permite a este usuario programar tareas.".to_owned(),
            code => format!("El Programador de tareas de Windows no responde (código {:08X}).", code.0),
        })
    }

    /// COM necesita su propio hilo.
    fn with_folder(
        work: impl FnOnce(&ITaskFolder) -> windows::core::Result<()> + Send,
    ) -> Result<()> {
        let run = move || -> windows::core::Result<()> {
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
            let result = (|| {
                let empty = VARIANT::default();
                let service: ITaskService = unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_ALL) }?;
                unsafe { service.Connect(&empty, &empty, &empty, &empty) }?;
                work(&unsafe { service.GetFolder(&BSTR::from("\\")) }?)
            })();
            unsafe { CoUninitialize() };
            result
        };
        std::thread::scope(|s| s.spawn(run).join())
            .map_err(|_| AppError::other("El Programador de tareas de Windows no responde."))?
            .map_err(failure)
    }

    pub fn register(xml: &str) -> Result<()> {
        with_folder(|folder| {
            let empty = VARIANT::default();
            let (xml, flags) = (BSTR::from(xml), TASK_CREATE_OR_UPDATE.0);
            let logon = TASK_LOGON_INTERACTIVE_TOKEN;
            unsafe { folder.RegisterTask(&name(), &xml, flags, &empty, &empty, logon, &empty) }.map(|_| ())
        })
    }

    pub fn remove() -> Result<()> {
        with_folder(|folder| match unsafe { folder.DeleteTask(&name(), 0) } {
            Err(e) if e.code() != NOT_FOUND => Err(e),
            _ => Ok(()),
        })
    }
}

/// Fuera de Windows, donde la aplicación solo se desarrolla, no se encarga a nadie.
#[cfg(not(windows))]
mod platform {
    use crate::error::Result;

    pub fn register(_xml: &str) -> Result<()> {
        Ok(())
    }

    pub fn remove() -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::Mode;

    fn task(when: When, enabled: bool) -> Task {
        Task {
            id: "1".into(),
            name: "Copia".into(),
            site: "1".into(),
            local_dir: "/tmp".into(),
            remote_dir: "/".into(),
            mode: Mode::Upload,
            delete_extra: false,
            when,
            enabled,
            since: 1_798_030_800_500,
            last: None,
        }
    }

    #[test]
    fn asks_windows_for_each_time() {
        let zone = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // El miércoles 23 de diciembre de 2026 a las 14:00 en Madrid.
        let now = Timestamp::from_second(1_798_030_800).unwrap();
        let daily = |enabled| task(When::Daily { time: "20:30".into(), days: vec![1, 3] }, enabled);
        let every = task(When::Every { minutes: 90 }, true);
        let found = triggers(&[daily(true), daily(true), daily(false), every], now, &zone);
        assert_eq!(found.len(), 2);
        let text = found.concat();
        assert!(text.contains("<StartBoundary>2026-12-23T20:30:00</StartBoundary>"), "{text}");
        assert!(text.contains("<DaysOfWeek><Monday /><Wednesday /></DaysOfWeek>"), "{text}");
        assert!(text.contains("<Interval>PT90M</Interval>"), "{text}");
        assert!(text.contains("<StartBoundary>2026-12-23T14:30:01Z</StartBoundary>"), "{text}");
        assert!(triggers(&[daily(false)], now, &zone).is_empty());

        let xml = definition(&found, Path::new("/Programas & cosas/cliente.exe"));
        let document = roxmltree::Document::parse(&xml).unwrap();
        let command = document.descendants().find(|n| n.has_tag_name("Command")).unwrap();
        assert_eq!(command.text(), Some("/Programas & cosas/cliente.exe"));
    }
}
