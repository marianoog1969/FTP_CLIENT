//! Una sesión con un servidor: una conexión para navegar y otras para transferir, de modo
//! que se pueda seguir navegando mientras se copian archivos.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex as StdMutex, OnceLock, Weak,
    },
    time::{Duration, Instant},
};

use tokio::sync::{Mutex, MutexGuard, Semaphore, SemaphorePermit};

use crate::{
    engine::{self, Context, Entry, RemoteClient, STALL_TIMEOUT},
    error::{AppError, Result},
};

type Client = Box<dyn RemoteClient>;

/// Tras este tiempo sin usarla se comprueba que la conexión siga viva.
const IDLE: Duration = Duration::from_secs(15);
/// Cada cuánto se mira si la conexión de navegación sigue viva.
const WATCH: Duration = Duration::from_secs(30);
/// Lo que se espera la respuesta en esa comprobación.
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Se llama cuando la conexión de navegación se pierde (`false`) o se recupera (`true`).
pub type OnLink = Box<dyn Fn(bool) + Send + Sync>;
pub const DEFAULT_CONNECTIONS: usize = 3;
pub const MAX_CONNECTIONS: usize = 8;

pub struct Session {
    pub ctx: Context,
    browse: Mutex<Browse>,
    pool: Pool,
    closed: AtomicBool,
    exact_times: AtomicBool,
    /// Lo último que se ha sabido de la conexión de navegación.
    up: AtomicBool,
    on_link: OnceLock<OnLink>,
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

/// Conexiones para transferir. Se abren según hacen falta, hasta el máximo elegido o el que admita
/// el servidor.
struct Pool {
    /// Un permiso por conexión. Son justos: quien antes espera, antes pasa.
    permits: Semaphore,
    state: StdMutex<PoolState>,
}

struct PoolState {
    idle: Vec<(Client, Instant)>,
    /// Conexiones abiertas, en uso o libres.
    open: usize,
    /// Reservas sin devolver.
    leased: usize,
    /// Permisos que existen. Bajarlos espera a que se devuelvan los que están en uso.
    permits: usize,
    wanted: usize,
    /// Máximo que ha mostrado admitir el servidor. Se olvida cuando no queda nada en marcha.
    cap: Option<usize>,
}

impl PoolState {
    fn target(&self) -> usize {
        self.cap.map_or(self.wanted, |cap| cap.min(self.wanted)).max(1)
    }
}

impl Pool {
    fn new(size: usize) -> Self {
        Self {
            permits: Semaphore::new(size),
            state: StdMutex::new(PoolState {
                idle: Vec::new(),
                open: 0,
                leased: 0,
                permits: size,
                wanted: size,
                cap: None,
            }),
        }
    }

    fn change(&self, change: impl FnOnce(&mut PoolState)) {
        let mut state = self.state.lock().unwrap();
        change(&mut state);
        let target = state.target();
        if target > state.permits {
            self.permits.add_permits(target - state.permits);
            state.permits = target;
        } else {
            state.permits -= self.permits.forget_permits(state.permits - target);
        }
    }
}

/// Conexión reservada para transferir. Si no se devuelve con `keep`, se cierra: una operación
/// cortada a medias la deja en un estado que no es fiable.
pub struct TransferLease<'a> {
    session: &'a Session,
    own: Option<Client>,
    /// Ocupado solo si el servidor no deja abrir una segunda conexión.
    shared: Option<MutexGuard<'a, Browse>>,
    /// Falta en las reservas urgentes, que no esperan turno.
    permit: Option<SemaphorePermit<'a>>,
}

impl TransferLease<'_> {
    /// La conexión, abriéndola de nuevo si se había descartado.
    pub async fn client(&mut self) -> Result<&mut dyn RemoteClient> {
        let ctx = &self.session.ctx;
        let client = match self.shared.as_mut() {
            Some(browse) => match &mut browse.client {
                Some(client) => client,
                empty => empty.insert(engine::connect(ctx).await?),
            },
            None => {
                if self.own.is_none() {
                    self.own = Some(engine::connect(ctx).await?);
                    self.session.pool.state.lock().unwrap().open += 1;
                }
                self.own.as_mut().expect("se acaba de conectar")
            }
        };
        Ok(client.as_mut())
    }

    /// Descarta la conexión: tras un corte o una cancelación su estado no es fiable.
    pub fn discard(&mut self) {
        match self.shared.as_mut() {
            Some(browse) => browse.client = None,
            None => {
                if self.own.take().is_some() {
                    self.session.pool.state.lock().unwrap().open -= 1;
                }
            }
        }
    }

    /// Devuelve la conexión para que la aproveche otro.
    pub fn keep(mut self) {
        if let Some(client) = self.own.take() {
            self.session.pool.state.lock().unwrap().idle.push((client, Instant::now()));
        }
        // Deja la compartida a quien navega.
        self.shared = None;
    }
}

impl Drop for TransferLease<'_> {
    fn drop(&mut self) {
        self.discard();
        let permit = self.permit.take();
        self.session.pool.change(|p| {
            p.leased -= 1;
            if p.leased == 0 {
                p.cap = None;
            }
            // Si sobran permisos, este no pasa a quien espera.
            if let Some(permit) = permit.filter(|_| p.permits > p.target()) {
                permit.forget();
                p.permits -= 1;
            }
        });
    }
}

impl Session {
    pub async fn open(ctx: Context) -> Result<(Self, String, Vec<Entry>)> {
        let mut client = engine::connect(&ctx).await?;
        let home = client.home().await?;
        let (path, entries) = client.list(&home).await?;
        let exact_times = AtomicBool::new(client.exact_times());
        let session = Self {
            ctx,
            exact_times,
            browse: Mutex::new(Browse { client: Some(client), used: Instant::now() }),
            pool: Pool::new(DEFAULT_CONNECTIONS),
            closed: AtomicBool::new(false),
            up: AtomicBool::new(true),
            on_link: OnceLock::new(),
        };
        Ok((session, path, entries))
    }

    /// Sesión sin nadie navegando, para continuar transferencias. Se cierra sola al acabarlas.
    pub fn detached(ctx: Context) -> Self {
        Self {
            ctx,
            browse: Mutex::new(Browse { client: None, used: Instant::now() }),
            pool: Pool::new(DEFAULT_CONNECTIONS),
            closed: AtomicBool::new(true),
            exact_times: AtomicBool::new(false),
            up: AtomicBool::new(true),
            on_link: OnceLock::new(),
        }
    }

    /// Cuántos archivos se copian a la vez.
    pub fn set_connections(&self, count: usize) {
        self.pool.change(|p| p.wanted = count.clamp(1, MAX_CONNECTIONS));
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
            self.reconnect(&mut browse).await?;
        }
        browse.used = Instant::now();
        Ok(BrowseLease(browse))
    }

    async fn reconnect(&self, browse: &mut Browse) -> Result<()> {
        let connected = engine::connect(&self.ctx).await;
        self.report(connected.is_ok());
        browse.client = Some(connected?);
        browse.used = Instant::now();
        Ok(())
    }

    fn report(&self, up: bool) {
        if self.up.swap(up, Ordering::Relaxed) != up && !self.closed.load(Ordering::Relaxed) {
            if let Some(on_link) = self.on_link.get() {
                on_link(up);
            }
        }
    }

    /// Vigila la conexión de navegación hasta que se cierre la sesión.
    pub async fn watch(session: Weak<Self>, on_link: OnLink) {
        if let Some(session) = session.upgrade() {
            let _ = session.on_link.set(on_link);
        }
        loop {
            tokio::time::sleep(WATCH).await;
            match session.upgrade() {
                Some(session) if !session.closed.load(Ordering::Relaxed) => session.check().await,
                _ => return,
            }
        }
    }

    /// Comprueba que la conexión siga viva. Si se ha caído lo intenta una vez: con eso basta cuando el
    /// servidor la cierra por inactiva. Después no insiste hasta que alguien la necesite.
    pub async fn check(&self) {
        // Si está ocupada, quien la usa ya verá si falla.
        let Ok(mut browse) = self.browse.try_lock() else { return };
        if !self.up.load(Ordering::Relaxed) {
            return;
        }
        let idle = browse.used.elapsed();
        if let Some(client) = browse.client.as_mut() {
            if idle < IDLE {
                return;
            }
            let alive = tokio::time::timeout(PROBE_TIMEOUT, client.home()).await;
            if alive.is_ok_and(|r| !r.is_err_and(|e| e.is_lost())) {
                return;
            }
            (self.ctx.log)("Conexión perdida. Reconectando".into());
            browse.client = None;
        }
        if let Err(error) = self.reconnect(&mut browse).await {
            (self.ctx.log)(format!("No se ha podido reconectar: {error}"));
        }
    }

    pub async fn list(&self, path: &str) -> Result<(String, Vec<Entry>)> {
        let mut retried = false;
        loop {
            let mut lease = self.browse().await?;
            let result = timed(lease.client().list(path)).await;
            self.exact_times.store(lease.client().exact_times(), Ordering::Relaxed);
            match lease.finish(result) {
                Err(e) if e.is_lost() && !retried => {
                    retried = true;
                    (self.ctx.log)("Conexión perdida. Reconectando".into());
                }
                other => return other,
            }
        }
    }

    /// Las fechas del último listado son exactas.
    pub fn exact_times(&self) -> bool {
        self.exact_times.load(Ordering::Relaxed)
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        let mut lease = self.browse().await?;
        let result = timed(lease.client().mkdir(path)).await;
        lease.finish(result)
    }

    /// Espera turno para transferir. La conexión puede no estar abierta todavía.
    pub async fn lease(&self) -> TransferLease<'_> {
        let permit = self.pool.permits.acquire().await.expect("no se cierra nunca");
        let mut state = self.pool.state.lock().unwrap();
        state.leased += 1;
        // Las que llevan un rato paradas puede haberlas cerrado el servidor.
        let before = state.idle.len();
        state.idle.retain(|(_, since)| since.elapsed() < IDLE);
        state.open -= before - state.idle.len();
        let own = state.idle.pop().map(|(client, _)| client);
        TransferLease { session: self, own, shared: None, permit: Some(permit) }
    }

    /// Reserva sin esperar turno, para limpiar lo que deja una cancelación.
    pub async fn urgent_lease(&self) -> TransferLease<'_> {
        self.pool.state.lock().unwrap().leased += 1;
        let mut lease = TransferLease { session: self, own: None, shared: None, permit: None };
        if lease.client().await.is_err() {
            lease.shared = Some(self.browse.lock().await);
        }
        lease
    }

    /// Hay más conexiones en uso de las que tocan.
    pub fn over_limit(&self) -> bool {
        let state = self.pool.state.lock().unwrap();
        state.permits > state.target()
    }

    /// Reserva una conexión ya abierta. Si el servidor no admite ninguna más se espera a que quede
    /// libre una de las que hay, y si no hay ninguna se usa la de navegar.
    pub async fn connected_lease(&self) -> Result<TransferLease<'_>> {
        loop {
            let mut lease = self.lease().await;
            let Err(error) = lease.client().await.map(|_| ()) else { return Ok(lease) };
            if self.refused() {
                continue;
            }
            let browse = self.browse.lock().await;
            if browse.client.is_none() {
                return Err(error);
            }
            (self.ctx.log)(
                "El servidor no admite otra conexión: se usa la misma para transferir".into(),
            );
            self.pool.change(|p| p.cap = Some(1));
            lease.shared = Some(browse);
            return Ok(lease);
        }
    }

    /// Reserva otra conexión para ayudar en un trabajo que ya tiene una, si el servidor la admite.
    pub async fn extra_lease(&self) -> Option<TransferLease<'_>> {
        let mut lease = self.lease().await;
        if lease.client().await.is_err() {
            self.refused();
            return None;
        }
        Some(lease)
    }

    /// No se ha podido abrir otra conexión. Si ya hay alguna, se toma como el máximo del servidor.
    fn refused(&self) -> bool {
        let open = self.pool.state.lock().unwrap().open;
        if open > 0 {
            (self.ctx.log)(format!("El servidor no admite más conexiones: se transfiere con {open}"));
            self.pool.change(|p| p.cap = Some(open));
        }
        open > 0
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
        let idle = {
            let mut state = self.pool.state.lock().unwrap();
            state.open -= state.idle.len();
            std::mem::take(&mut state.idle)
        };
        for mut client in browse.into_iter().chain(idle.into_iter().map(|(client, _)| client)) {
            client.quit().await;
        }
    }
}

pub async fn timed<T>(work: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(STALL_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(AppError::lost("El servidor ha dejado de responder.")))
}
