//! Una sesión con un servidor: una conexión para navegar y otra para transferir, de modo que
//! se pueda seguir navegando mientras se copian archivos.

use tokio::sync::{Mutex, MutexGuard};

use crate::{
    engine::{self, Context, Entry, RemoteClient, STALL_TIMEOUT},
    error::{AppError, Result},
};

type Slot = Option<Box<dyn RemoteClient>>;

pub struct Session {
    pub ctx: Context,
    browse: Mutex<Slot>,
    transfer: Mutex<Slot>,
}

/// Conexión reservada para un trabajo de transferencia.
pub struct TransferLease<'a> {
    session: &'a Session,
    own: MutexGuard<'a, Slot>,
    /// Ocupado solo si el servidor no deja abrir una segunda conexión.
    shared: Option<MutexGuard<'a, Slot>>,
}

impl TransferLease<'_> {
    /// Conexión lista para usarse; la abre si hace falta.
    pub async fn client(&mut self) -> Result<&mut Box<dyn RemoteClient>> {
        if self.shared.is_none() && self.own.is_none() {
            match engine::connect(&self.session.ctx).await {
                Ok(client) => *self.own = Some(client),
                Err(e) => {
                    let browse = self.session.browse.lock().await;
                    if browse.is_none() {
                        return Err(e);
                    }
                    (self.session.ctx.log)(
                        "El servidor no admite otra conexión: se usa la misma para transferir".into(),
                    );
                    self.shared = Some(browse);
                }
            }
        }
        let slot = self.shared.as_mut().unwrap_or(&mut self.own);
        if slot.is_none() {
            **slot = Some(engine::connect(&self.session.ctx).await?);
        }
        Ok(slot.as_mut().expect("se acaba de conectar"))
    }

    /// Descarta la conexión: tras un corte o una cancelación su estado no es fiable.
    pub fn discard(&mut self) {
        **self.shared.as_mut().unwrap_or(&mut self.own) = None;
    }
}

impl Session {
    pub async fn open(ctx: Context) -> Result<(Self, String, Vec<Entry>)> {
        let mut client = engine::connect(&ctx).await?;
        let home = client.home().await?;
        let (path, entries) = client.list(&home).await?;
        let session = Self { ctx, browse: Mutex::new(Some(client)), transfer: Mutex::new(None) };
        Ok((session, path, entries))
    }

    pub async fn list(&self, path: &str) -> Result<(String, Vec<Entry>)> {
        let mut slot = self.browse.lock().await;
        let mut reconnected = false;
        loop {
            let client = match slot.as_mut() {
                Some(client) => client,
                None => {
                    reconnected = true;
                    slot.insert(engine::connect(&self.ctx).await?)
                }
            };
            let result = timed(client.list(path)).await;
            match result {
                // Los servidores cierran las conexiones inactivas: se reconecta una vez.
                Err(e) if e.is_lost() => {
                    *slot = None;
                    if reconnected {
                        return Err(e);
                    }
                    (self.ctx.log)("Conexión perdida. Reconectando".into());
                }
                other => return other,
            }
        }
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        let mut slot = self.browse.lock().await;
        let client = match slot.as_mut() {
            Some(client) => client,
            None => slot.insert(engine::connect(&self.ctx).await?),
        };
        let result = timed(client.mkdir(path)).await;
        if result.as_ref().is_err_and(AppError::is_lost) {
            *slot = None;
        }
        result
    }

    pub async fn lease(&self) -> TransferLease<'_> {
        TransferLease { session: self, own: self.transfer.lock().await, shared: None }
    }

    pub async fn close(&self) {
        for slot in [&self.browse, &self.transfer] {
            // Si está ocupada, la cierra quien la tenga al soltarla.
            if let Ok(mut slot) = slot.try_lock() {
                if let Some(mut client) = slot.take() {
                    client.quit().await;
                }
            }
        }
    }
}

pub async fn timed<T>(work: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(STALL_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(AppError::lost("El servidor ha dejado de responder.")))
}
