//! Error único de la aplicación. Se serializa tal cual hacia la interfaz.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum AppError {
    /// El servidor presenta un certificado o una clave que el usuario aún no ha aceptado.
    Untrusted {
        subject: TrustSubject,
        host: String,
        fingerprint: String,
        /// Huella aceptada antes para este servidor, si ha cambiado.
        previous: Option<String>,
        detail: String,
    },
    /// Usuario, contraseña o clave rechazados.
    Auth { message: String },
    /// La conexión se ha caído: tiene sentido reconectar y reintentar.
    Lost { message: String },
    Cancelled,
    /// Lo que quedó a medias no se puede continuar: hay que empezar el archivo de nuevo.
    CannotResume,
    Other { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TrustSubject {
    Certificate,
    HostKey,
}

pub type Result<T> = std::result::Result<T, AppError>;

impl AppError {
    pub fn other(message: impl Into<String>) -> Self {
        Self::Other { message: message.into() }
    }

    pub fn lost(message: impl Into<String>) -> Self {
        Self::Lost { message: message.into() }
    }

    pub fn read_only() -> Self {
        Self::other("Este sitio está marcado como de solo lectura: no se cambia nada en el servidor.")
    }

    pub fn is_lost(&self) -> bool {
        matches!(self, Self::Lost { .. })
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Untrusted { host, .. } => write!(f, "No se ha confirmado la identidad de {host}."),
            Self::Auth { message } | Self::Lost { message } | Self::Other { message } => {
                f.write_str(message)
            }
            Self::CannotResume => f.write_str("No se puede reanudar el archivo."),
            Self::Cancelled => f.write_str("Cancelado."),
        }
    }
}

impl std::error::Error for AppError {}

/// Errores del disco local.
pub fn local_error(path: &std::path::Path, error: std::io::Error) -> AppError {
    use std::io::ErrorKind::*;
    let path = path.display();
    AppError::other(match error.kind() {
        NotFound => format!("No existe {path}."),
        PermissionDenied => format!("Windows no permite acceder a {path}."),
        StorageFull => format!("No queda espacio en el disco para {path}."),
        _ => format!("{path}: {error}"),
    })
}
