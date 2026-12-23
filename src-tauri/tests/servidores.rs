//! Pruebas contra servidores reales. Se levantan con `pruebas/servidores.sh DIR` y se lanzan con
//! `FTP_PRUEBAS=DIR cargo test --test servidores`. Sin esa variable no hacen nada.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use cliente_ftp_lib::{
    engine::{ConnectParams, Context, EntryKind, Protocol},
    error::{AppError, TrustSubject},
    session::Session,
    transfer::{plan, run, Direction, OnConflict, Outcome, Request, Snapshot},
    trust::TrustStore,
};
use tokio_util::sync::CancellationToken;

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
        }
    }

    fn context(&self, params: ConnectParams) -> Context {
        let trust = Arc::new(TrustStore::open(self.temp.path().join("confianza.json")));
        Context::new(params, trust, Arc::new(|line| println!("  · {line}")))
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

async fn transfer(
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
    let plan = plan(session, &request).await.unwrap();
    let conflicts = plan.summary().conflicts.len();
    let last = Mutex::new(Snapshot::default());
    let report = |s| *last.lock().unwrap() = s;
    let outcome = run(session, direction, plan, on_conflict, &CancellationToken::new(), &report).await;
    (conflicts, outcome, last.into_inner().unwrap())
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
    let remote_dir = format!("/home/ftpprueba/{protocol:?}-{port}-{}", std::process::id());
    session.mkdir(&remote_dir).await.unwrap();

    let up = |mode| transfer(&session, Direction::Upload, local.to_str().unwrap(), &["Año nuevo"], &remote_dir, mode);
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

    let (conflicts, outcome, _) = up(OnConflict::Skip).await;
    assert_eq!((conflicts, outcome.copied, outcome.skipped), (3, 0, 3));
    let (_, outcome, _) = up(OnConflict::Overwrite).await;
    assert_eq!(outcome.copied, 3, "{outcome:?}");

    let back = setup.temp.path().join("vuelta");
    std::fs::create_dir(&back).unwrap();
    let down = |mode| transfer(&session, Direction::Download, &remote_dir, &["Año nuevo"], back.to_str().unwrap(), mode);
    let (_, outcome, _) = down(OnConflict::Skip).await;
    assert_eq!(outcome.copied, 3, "{outcome:?}");
    let base = back.join("Año nuevo");
    assert!(std::fs::read(base.join("grande.bin")).unwrap() == big);
    assert_eq!(std::fs::read(base.join("sub carpeta").join("-raro (1) & ñ.txt")).unwrap(), b"uno\r\ndos\ntres\0");
    assert_eq!(std::fs::read(base.join("sub carpeta").join("cero.txt")).unwrap(), b"");
    assert!(base.join("vacía").is_dir());
    assert!(!base.join("grande.bin.parcial").exists());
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

/// Cancelar a mitad no deja restos y la sesión sigue sirviendo.
#[tokio::test]
async fn cancel_cleans_up() {
    let Some(setup) = setup() else { return };
    for (protocol, port) in [(Protocol::Ftps, 2123), (Protocol::Sftp, 2222)] {
        let session = setup.open(setup.params(protocol, port)).await;
        let name = format!("cancelar-{protocol:?}-{}.bin", std::process::id());
        let local = setup.temp.path().join("origen");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::File::create(local.join(&name)).unwrap().set_len(400 << 20).unwrap();
        let request = Request {
            direction: Direction::Upload,
            source_dir: local.to_str().unwrap().into(),
            names: vec![name.clone()],
            target_dir: "/home/ftpprueba".into(),
        };
        let planned = plan(&session, &request).await.unwrap();
        let token = CancellationToken::new();
        let stop = |s: Snapshot| {
            if s.bytes_done > 5 << 20 {
                token.cancel()
            }
        };
        let outcome = run(&session, Direction::Upload, planned, OnConflict::Skip, &token, &stop).await;
        assert!(outcome.cancelled && outcome.copied == 0, "{outcome:?}");
        let (_, entries) = session.list("/home/ftpprueba").await.unwrap();
        assert!(entries.iter().all(|e| e.name != name), "queda un archivo a medias");
        session.close().await;
    }
}
