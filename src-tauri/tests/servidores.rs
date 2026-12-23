//! Pruebas contra servidores reales. Se levantan con `pruebas/servidores.sh DIR` y se lanzan con
//! `FTP_PRUEBAS=DIR cargo test --test servidores`. Sin esa variable no hacen nada.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use cliente_ftp_lib::{
    background,
    edit::{Edits, Uploaded},
    engine::{
        proxy::{Proxy, ProxyKind},
        ConnectParams, Context, Entry, EntryKind, Protocol,
    },
    error::{AppError, TrustSubject},
    explore::{self, Pattern, Place},
    marks::Marks,
    ops::{self, Scope},
    queue::{JobView, Queue, State},
    schedule::{Schedule, Task, When},
    session::Session,
    sites::{Site, Sites},
    sync::{self, Action, Comparison, Mode, Reason},
    preview::{self, Preview},
    transfer::{plan, run, Direction, End, OnConflict, Outcome, Plan, Request, Signal, Snapshot},
    trust::TrustStore,
};
use tokio::sync::watch;

const PASSWORD: &str = "clave-ñ-1";

struct Setup {
    work: PathBuf,
    temp: tempfile::TempDir,
}

fn setup() -> Option<Setup> {
    let work = PathBuf::from(std::env::var_os("FTP_PRUEBAS")?);
    Some(Setup { work, temp: tempfile::tempdir().unwrap() })
}

impl Setup {
    fn params(&self, protocol: Protocol, port: u16) -> ConnectParams {
        ConnectParams {
            protocol,
            host: "127.0.0.1".into(),
            port,
            user: "ftpprueba".into(),
            password: PASSWORD.into(),
            key_file: None,
            read_only: false,
            direct: false,
        }
    }

    fn context(&self, params: ConnectParams) -> Context {
        let trust = Arc::new(TrustStore::open(self.temp.path().join("confianza.json")));
        Context::new(params, trust, Arc::new(|line| println!("  · {line}")))
    }

    /// Se abre cada vez desde el disco, como tras reiniciar la aplicación.
    fn marks(&self) -> Marks {
        Marks::open(self.temp.path().join("a-medias.json"))
    }

    /// Conecta aceptando la identidad del servidor la primera vez, como haría el usuario.
    async fn open(&self, params: ConnectParams) -> Session {
        let ctx = self.context(params.clone());
        match Session::open(ctx.clone()).await {
            Ok((session, ..)) => session,
            Err(AppError::Untrusted { fingerprint, previous, .. }) => {
                assert!(previous.is_none());
                ctx.trust.accept(&ctx.trust_key(), &fingerprint).unwrap();
                Session::open(self.context(params)).await.expect("conexión tras aceptar").0
            }
            Err(e) => panic!("{e:?}"),
        }
    }
}

async fn execute(session: &Session, marks: &Marks, plan: &Mutex<Plan>) -> (Outcome, Snapshot) {
    let last = Mutex::new(Snapshot::default());
    let report = |s| *last.lock().unwrap() = s;
    let signal = watch::Sender::new(Signal::Run);
    let outcome = run(session, marks, plan, signal.subscribe(), &report).await;
    (outcome, last.into_inner().unwrap())
}

async fn transfer(
    marks: &Marks,
    session: &Session,
    direction: Direction,
    from: &str,
    names: &[&str],
    to: &str,
    on_conflict: OnConflict,
) -> (usize, Outcome, Snapshot) {
    let request = Request {
        direction,
        source_dir: from.into(),
        names: names.iter().map(|n| n.to_string()).collect(),
        target_dir: to.into(),
    };
    let mut plan = plan(session, marks, &request).await.unwrap();
    let conflicts = plan.summary().conflicts.len();
    plan.resolve(on_conflict);
    let (outcome, last) = execute(session, marks, &Mutex::new(plan)).await;
    (conflicts, outcome, last)
}

fn sample(dir: &Path) -> Vec<u8> {
    let nested = dir.join("Año nuevo").join("sub carpeta");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(dir.join("Año nuevo").join("vacía")).unwrap();
    // Con saltos de línea de los dos tipos, para detectar una transferencia en modo texto.
    let big: Vec<u8> = (0..5_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(dir.join("Año nuevo").join("grande.bin"), &big).unwrap();
    std::fs::write(nested.join("-raro (1) & ñ.txt"), b"uno\r\ndos\ntres\0").unwrap();
    std::fs::write(nested.join("cero.txt"), b"").unwrap();
    big
}

async fn round_trip(protocol: Protocol, port: u16) {
    let Some(setup) = setup() else { return };
    let session = setup.open(setup.params(protocol, port)).await;
    let local = setup.temp.path().join("local");
    let big = sample(&local);
    set_age(&local.join("Año nuevo").join("grande.bin"), 100_000);
    let remote_dir = format!("/home/ftpprueba/{protocol:?}-{port}-{}", std::process::id());
    session.mkdir(&remote_dir).await.unwrap();

    let marks = setup.marks();
    let up = |mode| transfer(&marks, &session, Direction::Upload, local.to_str().unwrap(), &["Año nuevo"], &remote_dir, mode);
    let (conflicts, outcome, last) = up(OnConflict::Skip).await;
    assert_eq!((conflicts, outcome.copied), (0, 3), "{outcome:?}");
    assert!(outcome.problems.is_empty(), "{outcome:?}");
    assert_eq!((last.files_done, last.bytes_done), (3, last.bytes_total));

    let (real, entries) = session.list(&format!("{remote_dir}/Año nuevo")).await.unwrap();
    assert!(real.ends_with("/Año nuevo"));
    let find = |name: &str| entries.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("falta {name}"));
    assert_eq!(find("grande.bin").size, big.len() as u64);
    assert!(find("grande.bin").modified.is_some());
    assert_eq!(find("vacía").kind, EntryKind::Dir);
    assert!(find("vacía").permissions.is_some());

    let (conflicts, outcome, _) = up(OnConflict::Skip).await;
    assert_eq!((conflicts, outcome.copied, outcome.skipped), (3, 0, 3));
    let (_, outcome, _) = up(OnConflict::Overwrite).await;
    assert_eq!(outcome.copied, 3, "{outcome:?}");

    let back = setup.temp.path().join("vuelta");
    std::fs::create_dir(&back).unwrap();
    let down = |mode| transfer(&marks, &session, Direction::Download, &remote_dir, &["Año nuevo"], back.to_str().unwrap(), mode);
    let (_, outcome, _) = down(OnConflict::Skip).await;
    assert_eq!(outcome.copied, 3, "{outcome:?}");
    let base = back.join("Año nuevo");
    assert!(std::fs::read(base.join("grande.bin")).unwrap() == big);
    assert_eq!(std::fs::read(base.join("sub carpeta").join("-raro (1) & ñ.txt")).unwrap(), b"uno\r\ndos\ntres\0");
    assert_eq!(std::fs::read(base.join("sub carpeta").join("cero.txt")).unwrap(), b"");
    assert!(base.join("vacía").is_dir());
    assert!(!base.join("grande.bin.parcial").exists());
    // La fecha viaja en los dos sentidos.
    let modified = |path: PathBuf| std::fs::metadata(path).unwrap().modified().unwrap();
    let (sent, received) =
        (modified(local.join("Año nuevo").join("grande.bin")), modified(base.join("grande.bin")));
    assert!(sent.duration_since(received).unwrap() < Duration::from_secs(1));
    std::fs::write(base.join("grande.bin"), b"viejo").unwrap();
    assert_eq!(down(OnConflict::Overwrite).await.1.copied, 3);
    assert!(std::fs::read(base.join("grande.bin")).unwrap() == big);
    session.close().await;
}

#[tokio::test]
async fn ftp() {
    round_trip(Protocol::Ftp, 2121).await
}

#[tokio::test]
async fn ftp_with_mlsd() {
    round_trip(Protocol::Ftp, 2124).await
}

#[tokio::test]
async fn ftps_explicit() {
    round_trip(Protocol::Ftps, 2121).await
}

#[tokio::test]
async fn ftps_requires_session_reuse() {
    round_trip(Protocol::Ftps, 2123).await
}

#[tokio::test]
async fn ftps_implicit() {
    round_trip(Protocol::FtpsImplicit, 2990).await
}

#[tokio::test]
async fn ftp_with_a_single_connection() {
    round_trip(Protocol::Ftp, 2122).await
}

#[tokio::test]
async fn sftp() {
    round_trip(Protocol::Sftp, 2222).await
}

#[tokio::test]
async fn sftp_with_protected_key() {
    let Some(setup) = setup() else { return };
    let mut params = setup.params(Protocol::Sftp, 2222);
    params.key_file = Some(setup.work.join("id").to_str().unwrap().into());
    params.password = "frase".into();
    setup.open(params.clone()).await;
    params.password = "otra".into();
    let error = Session::open(setup.context(params)).await.err().unwrap();
    assert!(matches!(error, AppError::Auth { .. }), "{error:?}");
}

#[tokio::test]
async fn rejects_changed_identity_and_wrong_password() {
    let Some(setup) = setup() else { return };
    for (protocol, port, subject) in [
        (Protocol::Sftp, 2222, TrustSubject::HostKey),
        (Protocol::Ftps, 2123, TrustSubject::Certificate),
    ] {
        let mut params = setup.params(protocol, port);
        setup.open(params.clone()).await;
        params.password = "mala".into();
        let error = Session::open(setup.context(params.clone())).await.err().unwrap();
        assert!(matches!(error, AppError::Auth { .. }), "{error:?}");

        params.password = PASSWORD.into();
        let ctx = setup.context(params);
        ctx.trust.accept(&ctx.trust_key(), "otra huella").unwrap();
        match Session::open(ctx).await.err().unwrap() {
            AppError::Untrusted { subject: s, previous, .. } => {
                assert_eq!(s, subject);
                assert_eq!(previous.as_deref(), Some("otra huella"));
            }
            e => panic!("{e:?}"),
        }
    }
}

const ALL: [(Protocol, u16); 4] =
    [(Protocol::Ftp, 2121), (Protocol::Ftp, 2124), (Protocol::Ftps, 2123), (Protocol::Sftp, 2222)];

fn set_age(path: &Path, seconds: u64) {
    let time = std::time::SystemTime::now() - Duration::from_secs(seconds);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
}

/// Carpeta nueva en el servidor, para que las pruebas no se estorben.
async fn fresh_dir(session: &Session, name: &str) -> String {
    let params = &session.ctx.params;
    let dir = format!("/home/ftpprueba/{name}-{:?}-{}-{}", params.protocol, params.port, std::process::id());
    session.mkdir(&dir).await.unwrap();
    dir
}

/// Contenido que no se repite, para detectar un trozo cambiado de sitio.
fn noise(size: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut bytes = Vec::with_capacity(size + 8);
    while bytes.len() < size {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(size);
    bytes
}

fn request(direction: Direction, source_dir: &str, name: &str, target_dir: &str) -> Request {
    Request {
        direction,
        source_dir: source_dir.into(),
        names: vec![name.into()],
        target_dir: target_dir.into(),
    }
}

/// Ejecuta hasta que se hayan movido `bytes` y entonces manda `signal`.
async fn interrupt(session: &Session, marks: &Marks, plan: &Mutex<Plan>, bytes: u64, signal: Signal) -> Outcome {
    let sender = watch::Sender::new(Signal::Run);
    let report = |s: Snapshot| {
        if s.bytes_done > bytes {
            sender.send_replace(signal);
        }
    };
    run(session, marks, plan, sender.subscribe(), &report).await
}

/// Cancelar a mitad no deja restos y la sesión sigue sirviendo.
#[tokio::test]
async fn cancel_cleans_up() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in ALL {
        let session = setup.open(setup.params(protocol, port)).await;
        let remote = fresh_dir(&session, "cancelar").await;
        let marks = setup.marks();
        let local = setup.temp.path().join("origen");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::File::create(local.join("a.bin")).unwrap().set_len(400 << 20).unwrap();
        let request = request(Direction::Upload, local.to_str().unwrap(), "a.bin", &remote);
        let planned = Mutex::new(plan(&session, &marks, &request).await.unwrap());
        let outcome = interrupt(&session, &marks, &planned, 5 << 20, Signal::Cancel).await;
        assert_eq!((outcome.end, outcome.copied), (End::Cancelled, 0));
        let (_, entries) = session.list(&remote).await.unwrap();
        assert!(entries.is_empty(), "queda un archivo a medias");
        session.close().await;
    }
}

/// Se pausa a mitad y se continúa con un plan nuevo, como tras cerrar y abrir la aplicación.
#[tokio::test]
async fn resumes_where_it_stopped() {
    let Some(setup) = setup() else { return };
    let content = noise(80 << 20);
    let local = setup.temp.path().join("origen");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(local.join("a.bin"), &content).unwrap();
    for (protocol, port) in ALL {
        let session = setup.open(setup.params(protocol, port)).await;
        let remote = fresh_dir(&session, "reanudar").await;
        let back = setup.temp.path().join(format!("vuelta-{port}"));
        std::fs::create_dir(&back).unwrap();
        for request in [
            request(Direction::Upload, local.to_str().unwrap(), "a.bin", &remote),
            request(Direction::Download, &remote, "a.bin", back.to_str().unwrap()),
        ] {
            let direction = request.direction;
            let first = Mutex::new(plan(&session, &setup.marks(), &request).await.unwrap());
            let outcome = interrupt(&session, &setup.marks(), &first, 30 << 20, Signal::Pause).await;
            assert_eq!((outcome.end, outcome.copied), (End::Paused, 0));

            let marks = setup.marks();
            let second = Mutex::new(plan(&session, &marks, &request).await.unwrap());
            assert!(second.lock().unwrap().summary().conflicts.is_empty(), "lo que quedó a medias es nuestro");
            let start = AtomicU64::new(0);
            let report = |s: Snapshot| {
                let _ = start.compare_exchange(0, s.bytes_done, Ordering::Relaxed, Ordering::Relaxed);
            };
            let signal = watch::Sender::new(Signal::Run);
            let outcome = run(&session, &marks, &second, signal.subscribe(), &report).await;
            assert_eq!((outcome.end, outcome.copied), (End::Done, 1), "{:?}", outcome.problems);
            let start = start.into_inner();
            assert!(start > 15 << 20, "{protocol:?} {direction:?} empezó en {start}");
        }
        let saved = Path::new(&remote).join("a.bin");
        assert!(std::fs::read(saved).unwrap() == content, "{protocol:?} {port}: subida dañada");
        assert!(std::fs::read(back.join("a.bin")).unwrap() == content, "{protocol:?} {port}: bajada dañada");
        session.close().await;
    }
}

/// Si lo que hay en el servidor ya no es nuestro principio, se sube entero.
#[tokio::test]
async fn does_not_resume_over_something_else() {
    let Some(setup) = setup() else { return };
    let content = noise(80 << 20);
    let local = setup.temp.path().join("origen");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(local.join("a.bin"), &content).unwrap();
    for (protocol, port) in ALL {
        let session = setup.open(setup.params(protocol, port)).await;
        let remote = fresh_dir(&session, "ajeno").await;
        let marks = setup.marks();
        let request = request(Direction::Upload, local.to_str().unwrap(), "a.bin", &remote);
        let planned = Mutex::new(plan(&session, &marks, &request).await.unwrap());
        let outcome = interrupt(&session, &marks, &planned, 10 << 20, Signal::Pause).await;
        assert_eq!(outcome.end, End::Paused);
        // El servidor puede estar escribiendo todavía lo último que le llegó.
        let saved = Path::new(&remote).join("a.bin");
        let mut size = 0;
        while size != std::fs::metadata(&saved).unwrap().len() {
            size = std::fs::metadata(&saved).unwrap().len();
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        std::fs::write(Path::new(&remote).join("a.bin"), vec![7u8; 12 << 20]).unwrap();
        let (outcome, _) = execute(&session, &marks, &planned).await;
        assert_eq!(outcome.copied, 1, "{outcome:?}");
        assert!(std::fs::read(Path::new(&remote).join("a.bin")).unwrap() == content);
        session.close().await;
    }
}

/// Un corte de red a mitad se recupera solo, sin repetir lo que ya había llegado.
#[tokio::test]
async fn reconnects_after_a_network_cut() {
    let Some(setup) = setup() else { return };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let passed = Arc::new(AtomicU64::new(0));
    let counter = passed.clone();
    tokio::spawn(async move {
        loop {
            let (mut client, _) = listener.accept().await.unwrap();
            let counter = counter.clone();
            tokio::spawn(async move {
                let mut server = tokio::net::TcpStream::connect("127.0.0.1:2222").await.unwrap();
                let (mut from, mut to) = client.split();
                let (mut back, mut forth) = server.split();
                let sending = async {
                    let mut buffer = vec![0; 64 << 10];
                    loop {
                        let n = tokio::io::AsyncReadExt::read(&mut from, &mut buffer).await.unwrap_or(0);
                        let before = counter.fetch_add(n as u64, Ordering::Relaxed);
                        // Corta la conexión una sola vez, al llegar a 30 MB.
                        let limit = 30 << 20;
                        if n == 0 || (before < limit && before + n as u64 >= limit) {
                            break;
                        }
                        if tokio::io::AsyncWriteExt::write_all(&mut forth, &buffer[..n]).await.is_err() {
                            break;
                        }
                    }
                };
                tokio::select! {
                    _ = sending => {}
                    _ = tokio::io::copy(&mut back, &mut to) => {}
                }
            });
        }
    });

    let session = setup.open(setup.params(Protocol::Sftp, port)).await;
    let remote = fresh_dir(&session, "corte").await;
    let content = noise(60 << 20);
    let local = setup.temp.path().join("origen");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(local.join("a.bin"), &content).unwrap();
    let marks = setup.marks();
    let (_, outcome, last) = transfer(
        &marks,
        &session,
        Direction::Upload,
        local.to_str().unwrap(),
        &["a.bin"],
        &remote,
        OnConflict::Skip,
    )
    .await;
    assert_eq!((outcome.end, outcome.copied), (End::Done, 1), "{:?}", outcome.problems);
    assert_eq!(last.bytes_done, last.bytes_total);
    assert!(std::fs::read(Path::new(&remote).join("a.bin")).unwrap() == content);
    let total = passed.load(Ordering::Relaxed);
    assert!(total < 75 << 20, "se ha vuelto a enviar demasiado: {total}");
}

async fn names(session: &Session, dir: &str) -> Vec<Entry> {
    let mut entries = session.list(dir).await.unwrap().1;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries
}

/// Prepara en el servidor, por la puerta de atrás, archivos del usuario de pruebas.
fn on_server(script: &str) {
    let status = std::process::Command::new("su")
        .args(["ftpprueba", "-c", &format!("umask 022; {script}")])
        .status()
        .unwrap();
    assert!(status.success());
}

#[tokio::test]
async fn renames_deletes_and_changes_permissions() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in ALL {
        let session = setup.open(setup.params(protocol, port)).await;
        let dir = fresh_dir(&session, "operaciones").await;
        on_server(&format!(
            "cd '{dir}' && mkdir -p fuera árbol/dentro && echo x > fuera/intacto && echo x > árbol/a.txt \
             && echo x > árbol/dentro/.oculto && ln -s '{dir}/fuera' árbol/enlace && ln -s '{dir}/fuera' suelto \
             && echo x > uno && echo x > dos"
        ));
        let mut lease = session.browse().await.unwrap();
        let client = lease.client();

        ops::rename(client, &format!("{dir}/uno"), &format!("{dir}/ñu 1")).await.unwrap();
        assert!(ops::rename(client, &format!("{dir}/dos"), &format!("{dir}/ñu 1")).await.is_err());

        let one = |name: &str| vec![name.to_string()];
        ops::chmod(client, &dir, &one("dos"), 0o600, Scope::Selected).await.unwrap();
        let report = ops::chmod(client, &dir, &one("árbol"), 0o640, Scope::Files).await.unwrap();
        assert!(report.problems.is_empty(), "{report:?}");
        assert_eq!(report.done, 2);
        let report = ops::chmod(client, &dir, &one("árbol"), 0o750, Scope::Dirs).await.unwrap();
        assert_eq!((report.done, report.problems.len()), (2, 0));
        lease.finish(Ok(())).unwrap();
        let permissions = |entries: &[Entry], name: &str| {
            entries.iter().find(|e| e.name == name).unwrap().permissions.clone().unwrap()
        };
        let top = names(&session, &dir).await;
        assert_eq!(permissions(&top, "dos"), "rw-------");
        assert_eq!(permissions(&top, "árbol"), "rwxr-x---");
        assert_eq!(permissions(&names(&session, &format!("{dir}/árbol")).await, "a.txt"), "rw-r-----");
        // El destino de un enlace no se toca.
        assert_eq!(permissions(&names(&session, &format!("{dir}/fuera")).await, "intacto"), "rw-r--r--");

        let mut lease = session.browse().await.unwrap();
        let chosen = vec!["árbol".to_string(), "suelto".into(), "dos".into()];
        let report = ops::delete(lease.client(), &dir, &chosen).await.unwrap();
        lease.finish(Ok(())).unwrap();
        assert!(report.problems.is_empty(), "{protocol:?} {port} {report:?}");
        let left: Vec<String> = names(&session, &dir).await.into_iter().map(|e| e.name).collect();
        assert_eq!(left, ["fuera", "ñu 1"], "{protocol:?} {port}");
        assert!(Path::new(&dir).join("fuera/intacto").exists(), "se ha borrado a través de un enlace");
        session.close().await;
    }
}

fn describe(found: &Comparison) -> Vec<(&str, Action, Reason)> {
    found.items.iter().map(|i| (i.path.as_str(), i.action, i.reason)).collect()
}

#[tokio::test]
async fn synchronizes_folders() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in ALL {
        let session = setup.open(setup.params(protocol, port)).await;
        let remote = fresh_dir(&session, "sincronizar").await;
        let marks = setup.marks();
        let local = setup.temp.path().join(format!("sitio-{port}"));
        std::fs::create_dir_all(local.join("css/vacía")).unwrap();
        for (name, text, age) in [("index.html", "hola", 900_000), ("css/a.css", "a{}", 900_000), ("b.txt", "b", 50)] {
            std::fs::write(local.join(name), text).unwrap();
            set_age(&local.join(name), age);
        }
        let compare = async |mode| {
            let request = sync::Request { mode, local_dir: local.clone(), remote_dir: remote.clone() };
            sync::compare(&session, &marks, &request).await.unwrap()
        };
        let apply = async |found: &Comparison| {
            let all: Vec<usize> = (0..found.items.len()).collect();
            for plan in sync::plans(found, &all).unwrap() {
                let (outcome, _) = execute(&session, &marks, &Mutex::new(plan)).await;
                assert_eq!(outcome.end, End::Done);
                assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
            }
        };

        let found = compare(Mode::Upload).await;
        assert_eq!(
            describe(&found),
            [
                ("b.txt", Action::Upload, Reason::Missing),
                ("css/a.css", Action::Upload, Reason::Missing),
                ("css/vacía", Action::Upload, Reason::Missing),
                ("index.html", Action::Upload, Reason::Missing),
            ]
        );
        apply(&found).await;
        for mode in [Mode::Upload, Mode::Download, Mode::Both] {
            let found = compare(mode).await;
            assert_eq!((describe(&found), found.same), (vec![], 3), "{protocol:?} {port} {mode:?}");
        }

        // Cambia el contenido sin cambiar el tamaño: solo lo delata la fecha.
        std::fs::write(local.join("index.html"), "HOLA").unwrap();
        on_server(&format!(
            "cd '{remote}' && echo nuevo > b.txt && touch -d '+1 hour' b.txt && mkdir -p viejo/sub && echo x > viejo/sub/x"
        ));
        let found = compare(Mode::Both).await;
        assert_eq!(
            describe(&found),
            [
                ("b.txt", Action::Download, Reason::Newer),
                ("index.html", Action::Upload, Reason::Newer),
                ("viejo/sub/x", Action::Download, Reason::Missing),
            ],
            "{protocol:?} {port}"
        );
        let found = compare(Mode::Upload).await;
        assert_eq!(
            describe(&found),
            [
                ("b.txt", Action::Upload, Reason::TargetNewer),
                ("index.html", Action::Upload, Reason::Newer),
                ("viejo", Action::DeleteRemote, Reason::Extra),
            ],
            "{protocol:?} {port}"
        );
        apply(&found).await;
        assert_eq!(std::fs::read(Path::new(&remote).join("index.html")).unwrap(), b"HOLA");
        assert!(!Path::new(&remote).join("viejo").exists());

        // Y al revés: lo que sobra aquí se borra aquí.
        on_server(&format!("cd '{remote}' && rm b.txt"));
        let found = compare(Mode::Download).await;
        assert_eq!(describe(&found), [("b.txt", Action::DeleteLocal, Reason::Extra)]);
        apply(&found).await;
        assert!(!local.join("b.txt").exists());
        session.close().await;
    }
}

#[tokio::test]
async fn edits_remote_files() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in ALL {
        let session = Arc::new(setup.open(setup.params(protocol, port)).await);
        let dir = fresh_dir(&session, "editar").await;
        on_server(&format!("echo uno > '{dir}/a.js'"));
        let remote = Path::new(&dir).join("a.js");
        let marks = setup.marks();
        let edits = Edits::new(setup.temp.path().join(format!("ediciones-{port}")), Arc::new(|_| {}));
        let copy = edits.open(1, session.clone(), &dir, "a.js").await.unwrap();
        assert_eq!(edits.open(1, session.clone(), &dir, "a.js").await.unwrap(), copy);
        let id = edits.list()[0].id;

        std::fs::write(&copy, "dos y más").unwrap();
        tokio::select! {
            _ = edits.watch() => {}
            _ = tokio::time::sleep(Duration::from_millis(2500)) => {}
        }
        assert!(edits.list()[0].changed);
        assert_eq!(edits.upload(id, &marks, false).await.unwrap(), Uploaded::Done);
        assert!(!edits.list()[0].changed);
        assert_eq!(std::fs::read_to_string(&remote).unwrap(), "dos y más");

        on_server(&format!("echo de otra persona > '{dir}/a.js'"));
        std::fs::write(&copy, "tres").unwrap();
        assert_eq!(edits.upload(id, &marks, false).await.unwrap(), Uploaded::Conflict);
        assert_eq!(std::fs::read_to_string(&remote).unwrap(), "de otra persona\n");
        assert_eq!(edits.upload(id, &marks, true).await.unwrap(), Uploaded::Done);
        assert_eq!(std::fs::read_to_string(&remote).unwrap(), "tres");
        edits.close(id);
        assert!(!copy.exists());
        session.close().await;
    }
}

/// Carpeta con muchos archivos pequeños y alguno grande.
fn many(dir: &Path) -> Vec<(String, Vec<u8>)> {
    std::fs::create_dir_all(dir).unwrap();
    let files: Vec<_> = (0..60)
        .map(|i| (format!("{i:02}.bin"), noise(if i % 20 == 0 { 3 << 20 } else { 2000 + i })))
        .collect();
    for (name, content) in &files {
        std::fs::write(dir.join(name), content).unwrap();
    }
    files
}

/// Varias conexiones a la vez copian lo mismo que una sola, también si el servidor admite menos.
#[tokio::test]
async fn copies_several_files_at_once() {
    let Some(setup) = setup() else { return };
    let local = setup.temp.path().join("muchos");
    let files = many(&local);
    // El 2125 solo admite dos conexiones: la de navegar y otra.
    for (protocol, port, expected) in [
        (Protocol::Ftp, 2121, 4),
        (Protocol::Ftps, 2123, 4),
        (Protocol::Sftp, 2222, 4),
        (Protocol::Ftp, 2125, 1),
    ] {
        let session = setup.open(setup.params(protocol, port)).await;
        session.set_connections(4);
        let remote = fresh_dir(&session, "varios").await;
        let back = setup.temp.path().join(format!("varios-{port}"));
        std::fs::create_dir(&back).unwrap();
        let marks = setup.marks();
        let top = setup.temp.path().to_str().unwrap();
        for request in [
            request(Direction::Upload, top, "muchos", &remote),
            request(Direction::Download, &remote, "muchos", back.to_str().unwrap()),
        ] {
            let planned = Mutex::new(plan(&session, &marks, &request).await.unwrap());
            let most = AtomicU64::new(0);
            let last = Mutex::new(Snapshot::default());
            let report = |s: Snapshot| {
                most.fetch_max(s.current.len() as u64, Ordering::Relaxed);
                *last.lock().unwrap() = s;
            };
            let signal = watch::Sender::new(Signal::Run);
            let outcome = run(&session, &marks, &planned, signal.subscribe(), &report).await;
            assert_eq!((outcome.end, outcome.copied), (End::Done, 60), "{:?}", outcome.problems);
            assert_eq!(most.into_inner(), expected, "{protocol:?} {port} {:?}", request.direction);
            let last = last.into_inner().unwrap();
            assert_eq!((last.files_done, last.bytes_done), (60, last.bytes_total));
        }
        for (name, content) in &files {
            let copy = std::fs::read(back.join("muchos").join(name)).unwrap();
            assert!(copy == *content, "{protocol:?} {port}: {name}");
        }
        // Se puede seguir navegando después.
        assert_eq!(names(&session, &format!("{remote}/muchos")).await.len(), 60);
        session.close().await;
    }
}

/// Cancelar con varios archivos en marcha no deja ninguno a medias.
#[tokio::test]
async fn cancel_cleans_up_every_connection() {
    let Some(setup) = setup() else { return };
    let local = setup.temp.path().join("grandes");
    std::fs::create_dir_all(&local).unwrap();
    for i in 0..4 {
        std::fs::File::create(local.join(format!("{i}.bin"))).unwrap().set_len(200 << 20).unwrap();
    }
    for (protocol, port) in ALL {
        let session = setup.open(setup.params(protocol, port)).await;
        let remote = fresh_dir(&session, "cancelar-varios").await;
        let marks = setup.marks();
        let request = request(Direction::Upload, setup.temp.path().to_str().unwrap(), "grandes", &remote);
        let planned = Mutex::new(plan(&session, &marks, &request).await.unwrap());
        let outcome = interrupt(&session, &marks, &planned, 30 << 20, Signal::Cancel).await;
        assert_eq!((outcome.end, outcome.copied), (End::Cancelled, 0));
        assert!(names(&session, &format!("{remote}/grandes")).await.is_empty(), "{protocol:?} {port}");
        session.close().await;
    }
}

/// La cola sigue donde estaba tras cerrar el programa, y no guarda la contraseña.
#[tokio::test]
async fn keeps_the_queue_between_runs() {
    let Some(setup) = setup() else { return };
    let local = setup.temp.path().join("origen");
    std::fs::create_dir_all(&local).unwrap();
    let content = noise(80 << 20);
    std::fs::write(local.join("a.bin"), &content).unwrap();
    let path = setup.temp.path().join("cola.json");
    let session = Arc::new(setup.open(setup.params(Protocol::Sftp, 2222)).await);
    let remote = fresh_dir(&session, "cola").await;
    let source = local.to_str().unwrap();
    let wait = async |queue: &Queue, wanted: fn(&JobView) -> bool| {
        for _ in 0..600 {
            if queue.list().first().is_some_and(wanted) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{:?}", queue.list());
    };

    let queue = Queue::open(path.clone(), Arc::new(setup.marks()), Arc::new(|_| {}));
    let planned = plan(&session, &queue.marks, &request(Direction::Upload, source, "a.bin", &remote)).await;
    let id = queue.add(1, session.clone(), planned.unwrap(), "a.bin".into(), remote.clone());
    queue.save().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]", "sin confirmar no se guarda");
    session.ctx.limits.upload.set(40 << 20);
    queue.start(id, OnConflict::Overwrite).await.unwrap();
    wait(&queue, |j| j.progress.as_ref().is_some_and(|p| p.bytes_done > 20 << 20)).await;
    // Se guarda en marcha, como si el programa se cerrara de golpe.
    queue.save().unwrap();
    queue.pause(id);
    wait(&queue, |j| j.state == State::Paused).await;
    session.close().await;
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains(PASSWORD) && saved.contains("a.bin"));

    let queue = Queue::open(path.clone(), Arc::new(setup.marks()), Arc::new(|_| {}));
    let [job] = &queue.list()[..] else { panic!("{:?}", queue.list()) };
    assert_eq!((job.state, job.label.as_str()), (State::Paused, "a.bin"));
    let (account, has_session) = queue.account(job.id).unwrap();
    assert!(!has_session && account.password.is_empty());
    let ctx = setup.context(ConnectParams { password: PASSWORD.into(), ..account });
    queue.resume(job.id, Some((0, Arc::new(Session::detached(ctx))))).await.unwrap();
    wait(&queue, |j| j.state == State::Done).await;
    assert!(std::fs::read(Path::new(&remote).join("a.bin")).unwrap() == content);
    queue.save().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]", "lo terminado no se guarda");
}

/// El límite vale para la suma de las conexiones.
#[tokio::test]
async fn respects_the_speed_limit() {
    let Some(setup) = setup() else { return };
    let local = setup.temp.path().join("varios");
    std::fs::create_dir_all(&local).unwrap();
    for i in 0..3 {
        std::fs::write(local.join(format!("{i}.bin")), noise(2 << 20)).unwrap();
    }
    for (protocol, port) in ALL {
        let session = setup.open(setup.params(protocol, port)).await;
        session.ctx.limits.upload.set(3 << 20);
        let remote = fresh_dir(&session, "limite").await;
        let start = std::time::Instant::now();
        let top = setup.temp.path().to_str().unwrap();
        let (_, outcome, _) =
            transfer(&setup.marks(), &session, Direction::Upload, top, &["varios"], &remote, OnConflict::Skip).await;
        assert_eq!(outcome.copied, 3, "{outcome:?}");
        let seconds = start.elapsed().as_secs_f64();
        assert!((1.6..4.0).contains(&seconds), "{protocol:?} {port}: {seconds}");
        session.close().await;
    }
}

#[tokio::test]
async fn read_only_sites_cannot_be_changed() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in [(Protocol::Ftp, 2121), (Protocol::Sftp, 2222)] {
        let owner = setup.open(setup.params(protocol, port)).await;
        let dir = fresh_dir(&owner, "solo-lectura").await;
        let local = setup.temp.path().join(format!("origen-{port}"));
        std::fs::create_dir(&local).unwrap();
        std::fs::write(local.join("a.txt"), b"hola").unwrap();
        let marks = setup.marks();
        let from = local.to_str().unwrap();
        let sent = transfer(&marks, &owner, Direction::Upload, from, &["a.txt"], &dir, OnConflict::Skip).await;
        assert_eq!(sent.1.copied, 1);

        let params = ConnectParams { read_only: true, ..setup.params(protocol, port) };
        let session = setup.open(params).await;
        assert!(session.mkdir(&format!("{dir}/nueva")).await.is_err());
        let mut lease = session.browse().await.unwrap();
        let names = ["a.txt".to_owned()];
        assert_eq!(ops::delete(lease.client(), &dir, &names).await.unwrap().done, 0);
        assert_eq!(ops::chmod(lease.client(), &dir, &names, 0o600, Scope::Selected).await.unwrap().done, 0);
        assert!(ops::rename(lease.client(), &format!("{dir}/a.txt"), &format!("{dir}/b.txt")).await.is_err());
        drop(lease);
        std::fs::write(local.join("a.txt"), b"otra cosa").unwrap();
        let (_, outcome, _) =
            transfer(&marks, &session, Direction::Upload, from, &["a.txt"], &dir, OnConflict::Overwrite).await;
        assert_eq!((outcome.copied, outcome.failed), (0, 1));
        // Bajar sí se puede, y el original sigue como estaba.
        let back = setup.temp.path().join(format!("vuelta-{port}"));
        std::fs::create_dir(&back).unwrap();
        let to = back.to_str().unwrap();
        let (_, outcome, _) =
            transfer(&marks, &session, Direction::Download, &dir, &["a.txt"], to, OnConflict::Overwrite).await;
        assert_eq!(outcome.copied, 1, "{outcome:?}");
        assert_eq!(std::fs::read(back.join("a.txt")).unwrap(), b"hola");
        session.close().await;
        owner.close().await;
    }
}

/// Proxy HTTP que cuenta las conexiones que pasan por él.
async fn http_proxy() -> (Proxy, Arc<AtomicU64>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicU64::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::Relaxed);
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(client.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                let target = head.split(' ').nth(1).unwrap().to_owned();
                let mut server = tokio::net::TcpStream::connect(target).await.unwrap();
                client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
            });
        }
    });
    let proxy = Proxy {
        kind: ProxyKind::Http,
        host: "127.0.0.1".into(),
        port,
        user: String::new(),
        password: String::new(),
    };
    (proxy, count)
}

#[tokio::test]
async fn connects_through_a_proxy() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in [(Protocol::Ftp, 2121), (Protocol::Ftps, 2123), (Protocol::Sftp, 2222)] {
        // Acepta antes la identidad del servidor.
        setup.open(setup.params(protocol, port)).await.close().await;
        let (proxy, count) = http_proxy().await;
        let mut ctx = setup.context(setup.params(protocol, port));
        ctx.proxy = Some(proxy);
        let (session, home, _) = Session::open(ctx).await.unwrap_or_else(|e| panic!("{protocol:?}: {e:?}"));
        assert_eq!(home, "/home/ftpprueba");
        // En FTP, los datos de cada listado van por otra conexión, que también tiene que pasar por él.
        let used = count.load(Ordering::Relaxed);
        assert_eq!(used, if protocol == Protocol::Sftp { 1 } else { 2 }, "{protocol:?}");
        session.close().await;
    }
}

#[tokio::test]
async fn searches_measures_and_previews_on_the_server() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in [(Protocol::Ftp, 2121), (Protocol::Ftp, 2124), (Protocol::Sftp, 2222)] {
        let session = Arc::new(setup.open(setup.params(protocol, port)).await);
        let dir = fresh_dir(&session, "buscar").await;
        on_server(&format!(
            "cd '{dir}' && mkdir -p 'uno/dos tres' && echo -n 12345 > 'uno/dos tres/Árbol.txt' \
             && echo -n 'añ' > arbol.md && ln -s . uno/bucle"
        ));
        let place = Place::Remote(session.clone());
        let cancel = tokio_util::sync::CancellationToken::new();
        let hits = Mutex::new(Vec::new());
        let report = |f: explore::Found| hits.lock().unwrap().extend(f.hits);
        let end = explore::search(&place, &dir, &Pattern::new("arbol"), &cancel, &report).await.unwrap();
        assert!(end.problems.is_empty(), "{end:?}");
        let mut found: Vec<_> =
            hits.into_inner().unwrap().into_iter().map(|h| format!("{}/{}", h.dir, h.entry.name)).collect();
        found.sort();
        assert_eq!(found, [format!("{dir}/arbol.md"), format!("{dir}/uno/dos tres/Árbol.txt")]);

        let size = explore::measure(&place, &dir, &["uno".into()], &cancel, &|_| {}).await.unwrap();
        assert_eq!(size.bytes, 5, "{protocol:?} {size:?}");

        let temp = setup.temp.path().join("vistas");
        let shown = preview::remote(&session, &dir, "arbol.md", &temp).await.unwrap();
        assert_eq!(shown, Preview::Text { text: "añ".into(), cut: false });
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0);
        session.close().await;
    }
}

/// Lo que hace el programa cuando lo abre Windows a la hora de una sincronización.
#[tokio::test(flavor = "multi_thread")]
async fn synchronizes_without_a_window() {
    let Some(setup) = setup() else { return };
    let data = setup.temp.path().join("datos");
    let local = setup.temp.path().join("web");
    std::fs::create_dir_all(local.join("fotos")).unwrap();
    std::fs::write(local.join("índice.html"), b"hola").unwrap();
    std::fs::write(local.join("fotos").join("a.jpg"), b"foto").unwrap();
    let remote = "/home/ftpprueba/programada";
    let mut session = setup.open(setup.params(Protocol::Sftp, 2222)).await;
    let names = ["programada".to_owned()];
    let mut lease = session.browse().await.unwrap();
    let _ = ops::delete(lease.client(), "/home/ftpprueba", &names).await;
    lease.finish(Ok(())).unwrap();
    session.mkdir(remote).await.unwrap();
    session.mkdir(&format!("{remote}/sobra")).await.unwrap();

    let sites = Sites::open(data.join("sitios.json"));
    let site: Site = serde_json::from_value(serde_json::json!({
        "id": "", "name": "Pruebas", "protocol": Protocol::Sftp, "host": "127.0.0.1", "port": 2222,
        "user": "ftpprueba", "keyFile": null, "remoteDir": null, "localDir": null,
    }))
    .unwrap();
    let site = sites.save(site, Some(PASSWORD.into())).unwrap();
    let task = |name: &str, local_dir: &Path, since: i64| Task {
        id: name.into(),
        name: name.into(),
        site: site.id.clone(),
        local_dir: local_dir.into(),
        remote_dir: remote.into(),
        mode: Mode::Upload,
        delete_extra: true,
        when: When::Every { minutes: 60 },
        enabled: true,
        since,
        last: None,
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let write = |tasks: &[Task]| {
        std::fs::write(data.join("programadas.json"), serde_json::to_vec(tasks).unwrap()).unwrap();
    };
    let schedule = Schedule::open(data.join("programadas.json"));
    let last = |name: &str| schedule.get(name).unwrap().last;

    // Sin haber confirmado nunca la identidad del servidor no se conecta.
    write(&[task("Web", &local, 0)]);
    let failures = background::work(&data).await;
    assert!(failures.len() == 1 && failures[0].1.contains("identidad"), "{failures:?}");
    std::fs::copy(setup.temp.path().join("confianza.json"), data.join("servidores-conocidos.json")).unwrap();

    // Una que falla no impide las demás, y la que no toca se queda como estaba.
    write(&[task("Web", &local, 0), task("Mala", &setup.temp.path().join("no existe"), 0), task("Luego", &local, now)]);
    let failures = background::work(&data).await;
    assert!(failures.len() == 1 && failures[0].0 == "Mala", "{failures:?}");
    let web = last("Web").unwrap();
    assert!(web.ok && web.text == "3 cambios hechos", "{web:?}");
    assert!(last("Luego").is_none() && schedule.due().is_empty());
    session = setup.open(setup.params(Protocol::Sftp, 2222)).await;
    let mut found: Vec<_> = session.list(remote).await.unwrap().1.into_iter().map(|e| e.name).collect();
    found.sort();
    assert_eq!(found, ["fotos", "índice.html"]);
    assert_eq!(session.list(&format!("{remote}/fotos")).await.unwrap().1[0].size, 4);
    assert!(std::fs::read_to_string(data.join("historial.jsonl")).unwrap().contains("índice.html"));
    assert!(!data.join("cola.json").exists());

    // Si vuelve a fallar no se avisa otra vez.
    let mut again = schedule.all();
    again.iter_mut().for_each(|t| t.since = 0);
    write(&again);
    assert!(background::work(&data).await.is_empty());
    assert_eq!(last("Web").unwrap().text, "Sin cambios que copiar");
    assert!(!last("Mala").unwrap().ok);
    sites.delete(&site.id).unwrap();
}
