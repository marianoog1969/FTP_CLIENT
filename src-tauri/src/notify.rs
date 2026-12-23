//! Mensajes de Windows, para cuando el programa no está a la vista.

/// Muestra un mensaje junto al reloj. Usa un icono de la bandeja que se quita solo: los avisos modernos
/// exigen que el programa esté instalado.
#[cfg(windows)]
pub fn show(window: isize, title: &str, text: &str) {
    use windows_sys::Win32::{
        Foundation::HWND,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{LoadIconW, IDI_APPLICATION},
        },
    };

    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

    fn fill(buffer: &mut [u16], text: &str) {
        let room = buffer.len() - 1;
        for (to, from) in buffer[..room].iter_mut().zip(text.encode_utf16()) {
            *to = from;
        }
    }

    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window as HWND;
    data.uID = id;
    data.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
    data.dwInfoFlags = NIIF_NONE;
    // El icono que tauri-build incrusta en el .exe tiene el mismo número que el genérico.
    data.hIcon = unsafe { LoadIconW(GetModuleHandleW(std::ptr::null()), IDI_APPLICATION) };
    if data.hIcon.is_null() {
        data.hIcon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
    }
    fill(&mut data.szTip, "Cliente FTP");
    fill(&mut data.szInfoTitle, title);
    fill(&mut data.szInfo, text);
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(12));
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = window as HWND;
        data.uID = id;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
    });
}

#[cfg(not(windows))]
pub fn show(_window: isize, title: &str, text: &str) {
    println!("{title}: {text}");
}
