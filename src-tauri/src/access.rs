//! Permisos de los archivos de este equipo.

use serde::Serialize;

/// Quién es el dueño y qué puede hacer cada cual.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Access {
    pub owner: Option<String>,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub who: String,
    /// Falso si es una denegación.
    pub allow: bool,
    pub rights: &'static str,
    pub inherited: bool,
}

pub use platform::{details, summary};

#[cfg(windows)]
mod platform {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};

    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE},
        Security::{
            AccessCheck,
            Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT},
            DuplicateToken, GetAce, LookupAccountSidW, MapGenericMask, SecurityImpersonation,
            ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GENERIC_MAPPING,
            GROUP_SECURITY_INFORMATION, INHERITED_ACE, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET,
            PSECURITY_DESCRIPTOR, PSID, TOKEN_DUPLICATE, TOKEN_QUERY,
        },
        Storage::FileSystem::{
            DELETE, FILE_ALL_ACCESS, FILE_APPEND_DATA, FILE_EXECUTE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ,
            FILE_GENERIC_WRITE, FILE_READ_DATA, FILE_WRITE_DATA,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    use super::{Access, Rule};
    use crate::error::{local_error, Result};

    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    const ALLOWED: u8 = 0;
    const DENIED: u8 = 1;
    const MAPPING: GENERIC_MAPPING = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };

    /// Con las palabras de la ventana de seguridad de Windows.
    fn describe(mask: u32) -> &'static str {
        let has = |rights: u32| mask & rights == rights;
        let write = FILE_WRITE_DATA | FILE_APPEND_DATA;
        match () {
            _ if has(FILE_ALL_ACCESS) => "Control total",
            _ if has(FILE_READ_DATA | write | DELETE) => "Modificar",
            _ if has(FILE_READ_DATA | write) => "Lectura y escritura",
            _ if has(FILE_READ_DATA | FILE_EXECUTE) => "Lectura y ejecución",
            _ if has(FILE_READ_DATA) => "Lectura",
            _ if has(write) => "Escritura",
            _ if mask == 0 => "Sin acceso",
            _ => "Especiales",
        }
    }

    struct Token(HANDLE);

    impl Drop for Token {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    struct Descriptor {
        raw: PSECURITY_DESCRIPTOR,
        owner: PSID,
        dacl: *mut ACL,
    }

    impl Drop for Descriptor {
        fn drop(&mut self) {
            unsafe { LocalFree(self.raw) };
        }
    }

    fn descriptor(path: &Path) -> Result<Descriptor> {
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut found = Descriptor { raw: null_mut(), owner: null_mut(), dacl: null_mut() };
        let wanted = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let code = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                wanted,
                &mut found.owner,
                null_mut(),
                &mut found.dacl,
                null_mut(),
                &mut found.raw,
            )
        };
        match code {
            0 => Ok(found),
            code => Err(local_error(path, std::io::Error::from_raw_os_error(code as i32))),
        }
    }

    /// Lo que puede hacer con el archivo quien usa el programa.
    pub fn summary(path: &Path) -> Option<&'static str> {
        let found = descriptor(path).ok()?;
        let mut token = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &mut token) } == 0 {
            return None;
        }
        let token = Token(token);
        let mut copy = null_mut();
        if unsafe { DuplicateToken(token.0, SecurityImpersonation, &mut copy) } == 0 {
            return None;
        }
        let copy = Token(copy);
        let mut privileges: PRIVILEGE_SET = unsafe { std::mem::zeroed() };
        let mut length = size_of::<PRIVILEGE_SET>() as u32;
        let (mut granted, mut status) = (0u32, 0i32);
        let checked = unsafe {
            AccessCheck(
                found.raw,
                copy.0,
                MAXIMUM_ALLOWED,
                &MAPPING,
                &mut privileges,
                &mut length,
                &mut granted,
                &mut status,
            )
        };
        if checked == 0 {
            return None;
        }
        Some(if status == 0 { "Sin acceso" } else { describe(granted) })
    }

    fn account(sid: PSID) -> String {
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut name_size, mut domain_size, mut kind) = (256u32, 256u32, 0i32);
        let found = unsafe {
            LookupAccountSidW(
                std::ptr::null(),
                sid,
                name.as_mut_ptr(),
                &mut name_size,
                domain.as_mut_ptr(),
                &mut domain_size,
                &mut kind,
            )
        };
        if found == 0 {
            return "Cuenta desconocida".into();
        }
        let text = |buffer: &[u16], size: u32| String::from_utf16_lossy(&buffer[..size as usize]);
        match (text(&domain, domain_size), text(&name, name_size)) {
            (domain, name) if domain.is_empty() => name,
            (domain, name) => format!("{domain}\\{name}"),
        }
    }

    pub fn details(path: &Path) -> Result<Access> {
        let found = descriptor(path)?;
        let mut access = Access {
            owner: (!found.owner.is_null()).then(|| account(found.owner)),
            rules: Vec::new(),
        };
        if found.dacl.is_null() {
            // Sin lista, Windows deja hacer de todo a cualquiera.
            access.rules.push(Rule { who: "Todos".into(), allow: true, rights: "Control total", inherited: false });
            return Ok(access);
        }
        let count = u32::from(unsafe { (*found.dacl).AceCount });
        for i in 0..count {
            let mut ace: *mut c_void = null_mut();
            if unsafe { GetAce(found.dacl, i, &mut ace) } == 0 {
                continue;
            }
            let header = unsafe { *ace.cast::<ACE_HEADER>() };
            let flags = u32::from(header.AceFlags);
            // Las demás clases no salen en archivos normales; las de solo herencia no afectan a este.
            if !matches!(header.AceType, ALLOWED | DENIED) || flags & INHERIT_ONLY_ACE != 0 {
                continue;
            }
            let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
            let mut mask = unsafe { (*ace).Mask };
            unsafe { MapGenericMask(&mut mask, &MAPPING) };
            access.rules.push(Rule {
                who: account(unsafe { &raw mut (*ace).SidStart }.cast()),
                allow: header.AceType == ALLOWED,
                rights: describe(mask),
                inherited: flags & INHERITED_ACE != 0,
            });
        }
        Ok(access)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_the_permissions_of_a_file() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.txt");
            std::fs::write(&path, b"x").unwrap();
            assert!(matches!(summary(&path), Some("Control total" | "Modificar")), "{:?}", summary(&path));
            let access = details(&path).unwrap();
            println!("{access:?}");
            assert!(access.owner.is_some() && access.rules.iter().any(|r| r.allow));
            assert!(details(&dir.path().join("no existe")).is_err());

            // Quitando la escritura a todo el mundo deja de poderse modificar. *S-1-1-0 es «Todos».
            let file = path.to_str().unwrap();
            let run = |args: &[&str]| std::process::Command::new("icacls").arg(file).args(args).output().unwrap();
            assert!(run(&["/deny", "*S-1-1-0:(WD,AD)"]).status.success());
            assert!(matches!(summary(&path), Some("Lectura" | "Lectura y ejecución")), "{:?}", summary(&path));
            assert!(details(&path).unwrap().rules.iter().any(|r| !r.allow && r.rights == "Escritura"));
            run(&["/reset"]);
        }
    }
}

/// Fuera de Windows, donde la aplicación solo se desarrolla, los permisos clásicos.
#[cfg(not(windows))]
mod platform {
    use std::{os::unix::fs::MetadataExt, path::Path};

    use super::{Access, Rule};
    use crate::error::{local_error, Result};

    fn describe(bits: u32) -> &'static str {
        match bits & 7 {
            0 => "Sin acceso",
            1 | 4 | 5 => "Lectura",
            _ => "Modificar",
        }
    }

    pub fn summary(path: &Path) -> Option<&'static str> {
        std::fs::metadata(path).ok().map(|m| describe(m.mode() >> 6))
    }

    pub fn details(path: &Path) -> Result<Access> {
        let mode = std::fs::metadata(path).map_err(|e| local_error(path, e))?.mode();
        let rule = |who: &str, shift: u32| Rule {
            who: who.into(),
            allow: true,
            rights: describe(mode >> shift),
            inherited: false,
        };
        let rules = vec![rule("Propietario", 6), rule("Grupo", 3), rule("Otros", 0)];
        Ok(Access { owner: None, rules })
    }
}
