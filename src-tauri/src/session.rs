//! Una sesión con un servidor: una conexión para navegar y otra para transferir, de modo que
//! se pueda seguir navegando mientras se copian archivos.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use tokio::sync::{Mutex, MutexGuard};

use crate::{
    engine::{self, Context, Entry, RemoteClient, STALL_TIMEOUT},
    error::{AppError, Result},
};

type Client = Box<dyn RemoteClient>;

/// Tras este tiempo sin usarla se comprueba que la conexión siga viva.
const IDLE: Duration = Duration::from_secs(15);

pub struct Session {
    pub ctx: Context,
    browse: Mutex<Browse>,
    transfer: Mutex<Option<Client>>,
    closed: AtomicBool,
}

struct Browse {
    client: Option<Client>,
    used: Instant,
}

/// Conexión de navegación reservada para una operación.
pub struct BrowseLease<'a>(MutexGuard<'a, Browse>);

impl BrowseLease<'_> {
    pub fn client(&mut self) -> &mut dyn RemoteClient {
        self.0.client.as_mut().expect("se reserva ya conectada").as_mut()
    }

    /// Devuelve la conexión, o la descarta si el resultado indica que se ha caído.
    pub fn finish<T>(mut self, result: Result<T>) -> Result<T> {
        self.0.used = Instant::now();
        if result.as_ref().is_err_and(AppError::is_lost) {
            self.0.client = None;
        }
        result
    }
}

/// Conexión reservada para un trabajo de transferencia.
pub struct TransferLease<'a> {
    session: &'a Session,
    own: MutexGuard<'a, Option<Client>>,
    /// Ocupado solo si el servidor no deja abrir una segunda conexión.
    shared: Option<MutexGuard<'a, Browse>>,
}

impl TransferLease<'_> {
    fn slot(&mut self) -> &mut Option<Client> {
        match self.shared.as_mut() {
            Some(browse) => &mut browse.client,
            None => &mut self.own,
        }
    }

    /// Conexión lista para usarse; la abre si hace falta.
    pub async fn client(&mut self) -> Result<&mut dyn RemoteClient> {
        if self.shared.is_none() && self.own.is_none() {
            match engine::connect(&self.session.ctx).await {
                Ok(client) => *self.own = Some(client),
                Err(e) => {
                    let browse = self.session.browse.lock().await;
                    if browse.client.is_none() {
                        return Err(e);
                    }
                    (self.session.ctx.log)(
                        "El servidor no admite otra conexión: se usa la misma para transferir".into(),
                    );
                    self.shared = Some(browse);
                }
            }
        }
        if self.slot().is_none() {
            let client = engine::connect(&self.session.ctx).await?;
            *self.slot() = Some(client);
        }
        Ok(self.slot().as_mut().expect("se acaba de conectar").as_mut())
    }

    /// Descarta la conexión: tras un corte o una cancelación su estado no es fiable.
    pub fn discard(&mut self) {
        *self.slot() = None;
    }
}

impl Session {
    pub async fn open(ctx: Context) -> Result<(Self, String, Vec<Entry>)> {
        let mut client = engine::connect(&ctx).await?;
        let home = client.home().await?;
        let (path, entries) = client.list(&home).await?;
        let session = Self {
            ctx,
            browse: Mutex::new(Browse { client: Some(client), used: Instant::now() }),
            transfer: Mutex::new(None),
            closed: AtomicBool::new(false),
        };
        Ok((session, path, entries))
    }

    /// Reserva la conexión de navegación, reconectando si el servidor la ha cerrado por inactiva.
    pub async fn browse(&self) -> Result<BrowseLease<'_>> {
        let mut browse = self.browse.lock().await;
        if browse.used.elapsed() > IDLE {
            if let Some(client) = browse.client.as_mut() {
                if timed(client.home()).await.is_err_and(|e| e.is_lost()) {
                    (self.ctx.log)("Conexión perdida. Reconectando".into());
                    browse.client = None;
                }
            }
        }
        if browse.client.is_none() {
            browse.client = Some(engine::connect(&self.ctx).await?);
        }
        browse.used = Instant::now();
        Ok(BrowseLease(browse))
    }

    pub async fn list(&self, path: &str) -> Result<(String, Vec<Entry>)> {
        let mut retried = false;
        loop {
            let mut lease = self.browse().await?;
            let result = timed(lease.client().list(path)).await;
            match lease.finish(result) {
                Err(e) if e.is_lost() && !retried => {
                    retried = true;
                    (self.ctx.log)("Conexión perdida. Reconectando".into());
                }
                other => return other,
            }
        }
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        let mut lease = self.browse().await?;
        let result = timed(lease.client().mkdir(path)).await;
        lease.finish(result)
    }

    pub async fn lease(&self) -> TransferLease<'_> {
        TransferLease { session: self, own: self.transfer.lock().await, shared: None }
    }

    pub async fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.release().await;
    }

    /// Cierra las conexiones libres de una sesión ya terminada. Lo llama también quien acaba un
    /// trabajo que la ha sobrevivido, como una transferencia reanudada tras desconectar.
    pub async fn release(&self) {
        if !self.closed.load(Ordering::Relaxed) {
            return;
        }
        let browse = self.browse.try_lock().ok().and_then(|mut b| b.client.take());
        let transfer = self.transfer.try_lock().ok().and_then(|mut t| t.take());
        for mut client in [browse, transfer].into_iter().flatten() {
            client.quit().await;
        }
    }
}

pub async fn timed<T>(work: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(STALL_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(AppError::lost("El servidor ha dejado de responder.")))
}
