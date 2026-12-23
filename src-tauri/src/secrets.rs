//! Contraseñas de los sitios en el Administrador de credenciales de Windows, que las cifra con la
//! cuenta del usuario.

pub use platform::{delete, read, write};

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_NOT_FOUND},
        Security::Credentials::{
            CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
            CRED_TYPE_GENERIC,
        },
    };

    use crate::error::{AppError, Result};

    /// Límite de Windows para una credencial genérica.
    const MAX_BYTES: usize = 5 * 512;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Nombre con el que se ve en el Administrador de credenciales.
    fn target(id: &str) -> Vec<u16> {
        wide(&format!("ClienteFTP/{id}"))
    }

    fn failure(action: &str, code: u32) -> AppError {
        AppError::other(format!("Windows no ha podido {action} la contraseña (código {code})."))
    }

    pub fn write(id: &str, user: &str, password: &str) -> Result<()> {
        let mut blob = password.as_bytes().to_vec();
        if blob.len() > MAX_BYTES {
            return Err(AppError::other("La contraseña es demasiado larga para guardarla en Windows."));
        }
        let (mut target, mut user) = (target(id), wide(user));
        let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
        credential.Type = CRED_TYPE_GENERIC;
        credential.TargetName = target.as_mut_ptr();
        credential.UserName = user.as_mut_ptr();
        credential.CredentialBlob = blob.as_mut_ptr();
        credential.CredentialBlobSize = blob.len() as u32;
        credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
        match unsafe { CredWriteW(&credential, 0) } {
            0 => Err(failure("guardar", unsafe { GetLastError() })),
            _ => Ok(()),
        }
    }

    pub fn read(id: &str) -> Result<Option<String>> {
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        if unsafe { CredReadW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) } == 0 {
            return match unsafe { GetLastError() } {
                ERROR_NOT_FOUND => Ok(None),
                code => Err(failure("leer", code)),
            };
        }
        let password = unsafe {
            let (data, size) = ((*found).CredentialBlob, (*found).CredentialBlobSize as usize);
            let bytes = if data.is_null() { &[] } else { std::slice::from_raw_parts(data, size) };
            let password = String::from_utf8_lossy(bytes).into_owned();
            CredFree(found.cast());
            password
        };
        Ok(Some(password))
    }

    pub fn delete(id: &str) -> Result<()> {
        if unsafe { CredDeleteW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let code = unsafe { GetLastError() };
            if code != ERROR_NOT_FOUND {
                return Err(failure("borrar", code));
            }
        }
        Ok(())
    }
}

/// Fuera de Windows, donde la aplicación solo se desarrolla, duran lo que dura el proceso.
#[cfg(not(windows))]
mod platform {
    use std::{collections::HashMap, sync::Mutex};

    use crate::error::Result;

    static SECRETS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn write(id: &str, _user: &str, password: &str) -> Result<()> {
        SECRETS.lock().unwrap().get_or_insert_default().insert(id.into(), password.into());
        Ok(())
    }

    pub fn read(id: &str) -> Result<Option<String>> {
        Ok(SECRETS.lock().unwrap().get_or_insert_default().get(id).cloned())
    }

    pub fn delete(id: &str) -> Result<()> {
        SECRETS.lock().unwrap().get_or_insert_default().remove(id);
        Ok(())
    }
}
