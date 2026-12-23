//! Averigua en qué carpeta se ha soltado algo fuera de la ventana: la que muestra el Explorador bajo el
//! puntero, o el escritorio. La descarga la hace después la cola, con su progreso y su reanudación.

use std::path::{Path, PathBuf};

/// Dónde está el puntero.
#[derive(Debug, PartialEq, Eq)]
pub enum Spot {
    Folder(PathBuf),
    /// Sobre este mismo programa.
    Own,
    /// Sobre algo que no es una carpeta.
    Elsewhere,
}

/// `desktop` es la carpeta del escritorio.
pub async fn under_pointer(desktop: Option<PathBuf>) -> Spot {
    let (send, receive) = tokio::sync::oneshot::channel();
    // El Explorador se consulta por COM, que necesita su propio hilo.
    std::thread::spawn(move || {
        let _ = send.send(platform::under_pointer(desktop.as_deref()));
    });
    let limit = std::time::Duration::from_secs(10);
    tokio::time::timeout(limit, receive).await.ok().and_then(|r| r.ok()).unwrap_or(Spot::Elsewhere)
}

#[cfg(windows)]
mod platform {
    use windows::{
        core::Interface,
        Win32::{
            Foundation::{HWND, POINT},
            System::{
                Com::{
                    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
                    CLSCTX_ALL, COINIT_APARTMENTTHREADED,
                },
                Ole::IOleWindow,
                Variant::VARIANT,
            },
            UI::{
                Accessibility::{CUIAutomation, IUIAutomation, UIA_ListItemControlTypeId},
                Shell::{
                    IFolderView, IShellBrowser, IShellWindows, SID_STopLevelBrowser, ShellWindows,
                    IPersistFolder2, SHGetNameFromIDList, SIGDN_FILESYSPATH,
                },
                WindowsAndMessaging::{
                    GetAncestor, GetClassNameW, GetCursorPos, GetWindowThreadProcessId, IsChild, IsWindowVisible,
                    WindowFromPoint, GA_ROOT,
                },
            },
        },
    };

    use super::{Path, PathBuf, Spot};

    struct Com;

    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    pub fn under_pointer(desktop: Option<&Path>) -> Spot {
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return Spot::Elsewhere;
        }
        let window = unsafe { WindowFromPoint(point) };
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        if process == std::process::id() {
            return Spot::Own;
        }
        if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
            return Spot::Elsewhere;
        }
        let _com = Com;
        let Some(folder) = folder_of(window, desktop) else { return Spot::Elsewhere };
        // Si justo debajo hay el icono de una subcarpeta, es ahí donde se ha soltado.
        let inside = item_at(point).map(|name| folder.join(name)).filter(|p| p.is_dir());
        Spot::Folder(inside.unwrap_or(folder))
    }

    fn folder_of(window: HWND, desktop: Option<&Path>) -> Option<PathBuf> {
        let root = unsafe { GetAncestor(window, GA_ROOT) };
        let mut class = [0u16; 64];
        let length = unsafe { GetClassNameW(root, &mut class) } as usize;
        // El escritorio es una ventana del Explorador que no sale en su lista.
        if matches!(String::from_utf16_lossy(&class[..length]).as_str(), "Progman" | "WorkerW") {
            return desktop.map(Path::to_path_buf);
        }
        folder_of_window(root, window).ok().flatten()
    }

    /// Carpeta que muestra una ventana del Explorador. En Windows 11 cada pestaña cuenta como una
    /// ventana con la misma raíz: vale la que contiene `inside` o, si no, la que está a la vista.
    pub(super) fn folder_of_window(root: HWND, inside: HWND) -> windows::core::Result<Option<PathBuf>> {
        let windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }?;
        let mut visible = None;
        for i in 0..unsafe { windows.Count() }? {
            let Ok(item) = (unsafe { windows.Item(&VARIANT::from(i)) }) else { continue };
            let Ok(services) = item.cast::<IServiceProvider>() else { continue };
            let browser = unsafe { services.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) };
            let Ok(browser) = browser else { continue };
            let Ok(tab) = browser.cast::<IOleWindow>().and_then(|w| unsafe { w.GetWindow() }) else { continue };
            if unsafe { GetAncestor(tab, GA_ROOT) } != root {
                continue;
            }
            let Ok(path) = shown_by(&browser) else { continue };
            if tab == inside || unsafe { IsChild(tab, inside) }.as_bool() {
                return Ok(Some(path));
            }
            if visible.is_none() && unsafe { IsWindowVisible(tab) }.as_bool() {
                visible = Some(path);
            }
        }
        Ok(visible)
    }

    /// Falla en los sitios que no son una carpeta del disco, como «Este equipo».
    fn shown_by(browser: &IShellBrowser) -> windows::core::Result<PathBuf> {
        unsafe {
            let view: IFolderView = browser.QueryActiveShellView()?.cast()?;
            let folder: IPersistFolder2 = view.GetFolder()?;
            let list = folder.GetCurFolder()?;
            let name = SHGetNameFromIDList(list, SIGDN_FILESYSPATH);
            CoTaskMemFree(Some(list.cast()));
            let name = name?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast()));
            Ok(PathBuf::from(path?))
        }
    }

    /// Nombre del icono o de la fila que hay en un punto.
    fn item_at(point: POINT) -> Option<String> {
        unsafe {
            let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok()?;
            let walker = automation.ControlViewWalker().ok()?;
            let mut element = automation.ElementFromPoint(point).ok()?;
            // Se puede haber soltado sobre el texto de la fila, que está dentro de ella.
            for _ in 0..4 {
                if element.CurrentControlType().ok()? == UIA_ListItemControlTypeId {
                    return element.CurrentName().ok().map(|n| n.to_string()).filter(|n| !n.is_empty());
                }
                element = walker.GetParentElement(&element).ok()?;
            }
            None
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, SetCursorPos};

        fn all_folders() -> Vec<(HWND, PathBuf)> {
            let list = || -> windows::core::Result<Vec<(HWND, PathBuf)>> {
                let windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }?;
                let mut found = Vec::new();
                for i in 0..unsafe { windows.Count() }? {
                    let Ok(item) = (unsafe { windows.Item(&VARIANT::from(i)) }) else { continue };
                    let services: IServiceProvider = item.cast()?;
                    let browser: IShellBrowser = unsafe { services.QueryService(&SID_STopLevelBrowser) }?;
                    let tab = unsafe { browser.cast::<IOleWindow>()?.GetWindow() }?;
                    if let Ok(path) = shown_by(&browser) {
                        found.push((unsafe { GetAncestor(tab, GA_ROOT) }, path));
                    }
                }
                Ok(found)
            };
            list().unwrap_or_default()
        }

        /// Abre una ventana del Explorador de verdad y pone el puntero encima.
        #[test]
        fn finds_the_folder_of_an_explorer_window() {
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
            let dir = tempfile::tempdir().unwrap();
            // Con el nombre largo, que es como lo da el Explorador.
            let wanted = std::fs::canonicalize(dir.path()).unwrap();
            let wanted = PathBuf::from(wanted.to_string_lossy().trim_start_matches(r"\\?\").to_owned());
            std::fs::create_dir(wanted.join("dentro")).unwrap();
            std::process::Command::new("explorer.exe").arg(&wanted).spawn().unwrap();
            let mut window = None;
            for _ in 0..60 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                window = all_folders().into_iter().find(|(_, path)| *path == wanted).map(|(w, _)| w);
                if window.is_some() {
                    break;
                }
            }
            let Some(root) = window else {
                // Un equipo sin escritorio no puede abrir ventanas.
                assert!(std::env::var_os("SIN_ESCRITORIO").is_some(), "no se ha abierto el Explorador");
                return;
            };
            std::thread::sleep(std::time::Duration::from_secs(2));
            assert_eq!(folder_of_window(root, root).unwrap().as_ref(), Some(&wanted));

            let mut area = Default::default();
            unsafe { GetWindowRect(root, &mut area) }.unwrap();
            println!("ventana {area:?}, delante {}", unsafe { GetForegroundWindow() } == root);
            let mut spots = Vec::new();
            for step in 3..9 {
                let x = area.left + (area.right - area.left) / 2;
                let y = area.top + (area.bottom - area.top) * step / 10;
                unsafe { SetCursorPos(x, y) }.unwrap();
                spots.push(under_pointer(None));
            }
            println!("{spots:?}");
            let known = [Spot::Folder(wanted.clone()), Spot::Folder(wanted.join("dentro"))];
            assert!(spots.iter().any(|s| known.contains(s)), "{spots:?}");
        }
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn under_pointer(_desktop: Option<&super::Path>) -> super::Spot {
        super::Spot::Elsewhere
    }
}
