//! Permite distribuir un único .exe al compilar con MinGW.
//!
//! Con MSVC el cargador de WebView2 se enlaza dentro del ejecutable. Con MinGW solo se puede
//! usar como DLL, y Windows exigiría tener `WebView2Loader.dll` junto al programa. Aquí se
//! definen las funciones que esa DLL exporta: la DLL oficial va incrustada, se guarda en los
//! datos locales de la aplicación y se carga la primera vez que hace falta.

use std::{ffi::c_void, path::PathBuf, sync::OnceLock};

use windows_sys::{
    core::{HRESULT, PCWSTR},
    Win32::{
        Foundation::HMODULE,
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
};

static LOADER: &[u8] = include_bytes!(env!("WEBVIEW2_LOADER"));
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

fn extract() -> std::io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join(crate::APP_ID);
    let path = dir.join("WebView2Loader.dll");
    // Se compara el contenido: nunca se carga una DLL distinta de la incrustada.
    if std::fs::read(&path).is_ok_and(|found| found == LOADER) {
        return Ok(path);
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&path, LOADER)?;
    Ok(path)
}

fn function(name: &'static std::ffi::CStr) -> Option<unsafe extern "system" fn() -> isize> {
    static MODULE: OnceLock<usize> = OnceLock::new();
    let module = *MODULE.get_or_init(|| {
        let Ok(path) = extract() else { return 0 };
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe { LoadLibraryW(wide.as_ptr()) as usize }
    });
    if module == 0 {
        return None;
    }
    unsafe { GetProcAddress(module as HMODULE, name.as_ptr().cast()) }
}

macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {$(
        /// # Safety
        /// Los mismos requisitos que la función homónima de `WebView2Loader.dll`.
        #[no_mangle]
        pub unsafe extern "system" fn $name($($arg: $ty),*) -> HRESULT {
            const NAME: &std::ffi::CStr = match std::ffi::CStr::from_bytes_with_nul(
                concat!(stringify!($name), "\0").as_bytes(),
            ) {
                Ok(name) => name,
                Err(_) => unreachable!(),
            };
            match function(NAME) {
                Some(f) => {
                    let f: unsafe extern "system" fn($($ty),*) -> HRESULT = std::mem::transmute(f);
                    f($($arg),*)
                }
                None => E_FAIL,
            }
        }
    )*};
}

forward! {
    CompareBrowserVersions(version1: PCWSTR, version2: PCWSTR, result: *mut i32);
    CreateCoreWebView2Environment(handler: *mut c_void);
    CreateCoreWebView2EnvironmentWithOptions(
        browser_folder: PCWSTR, user_data_folder: PCWSTR, options: *mut c_void, handler: *mut c_void
    );
    GetAvailableCoreWebView2BrowserVersionString(browser_folder: PCWSTR, version: *mut *mut u16);
    GetAvailableCoreWebView2BrowserVersionStringWithOptions(
        browser_folder: PCWSTR, options: *mut c_void, version: *mut *mut u16
    );
}
