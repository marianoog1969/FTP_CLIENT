import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, errorText, type About } from "./api";
import { Modal } from "./Dialogs";
import { newVersion } from "./updates";

const PUBLISHER = "Servicio de Informática CIS GUILLERMO MIRANDA - MURCIA";

const Key = ({ children }: { children: ReactNode }) => <kbd>{children}</kbd>;

const CHAPTERS: { title: string; body: ReactNode }[] = [
  {
    title: "Conectar",
    body: (
      <>
        <p>
          Al abrir el programa salen tus sitios guardados. Elige uno y pulsa <b>Conectar</b>, o haz
          doble clic sobre él.
        </p>
        <h4>Un servidor nuevo</h4>
        <ol>
          <li>
            Pulsa <b>Nuevo</b> y elige el protocolo que te haya dado quien administra el servidor.
          </li>
          <li>Escribe el servidor, el usuario y la contraseña.</li>
          <li>
            Pulsa <b>Guardar y conectar</b>, o <b>Conectar sin guardar</b> si es para una sola vez.
          </li>
        </ol>
        <h4>Qué protocolo usar</h4>
        <p>
          SFTP y FTPS cifran la conexión. <b>FTP sin cifrar</b> envía la contraseña a la vista: úsalo
          solo si el servidor no ofrece otra cosa.
        </p>
        <h4>«¿Confías en este servidor?»</h4>
        <p>
          La primera vez se muestra la huella del servidor. Compárala con la que te dé quien lo
          administra. Si más adelante cambia, el programa te avisa antes de conectar.
        </p>
        <h4>Varias conexiones</h4>
        <p>
          El botón + abre otra pestaña con su propia conexión. También puedes pulsar <Key>Ctrl+T</Key>.
        </p>
      </>
    ),
  },
  {
    title: "Subir y bajar archivos",
    body: (
      <>
        <p>
          A la izquierda está <b>este equipo</b> y a la derecha, el <b>servidor</b>. Selecciona los
          archivos y pulsa <b>Subir</b> o <b>Bajar</b>, entre los dos paneles.
        </p>
        <ul>
          <li>También puedes arrastrarlos de un panel a otro, o hacer doble clic en un archivo.</li>
          <li>Desde el Explorador de Windows, suéltalos sobre el panel del servidor.</li>
          <li>
            Para seleccionar varios, usa <Key>Ctrl</Key> o <Key>Mayús</Key> mientras pulsas.
          </li>
        </ul>
        <p>Si algún archivo ya existe en el destino, se pregunta antes de reemplazarlo.</p>
        <h4>Moverse por las carpetas</h4>
        <p>
          Pulsa cualquier carpeta de la ruta para ir a ella. Si pulsas en el hueco libre de la ruta,
          puedes escribirla.
        </p>
        <h4>Encontrar un archivo</h4>
        <p>
          El botón de la lupa, o <Key>Ctrl+F</Key>, filtra la carpeta abierta por nombre. Puedes usar
          comodines, como <code>*.jpg</code>. No busca dentro de las subcarpetas.
        </p>
      </>
    ),
  },
  {
    title: "Transferencias",
    body: (
      <>
        <p>
          El panel de abajo muestra lo que se está copiando. Cada transferencia se puede pausar,
          reanudar o cancelar.
        </p>
        <ul>
          <li>Si se corta la conexión, el programa lo vuelve a intentar hasta cinco veces.</li>
          <li>Los archivos grandes siguen donde estaban, sin empezar de cero.</li>
          <li>
            Si cierras el programa, lo que falte queda guardado en pausa. Al volver a abrirlo, pulsa{" "}
            <b>Reanudar</b>. Si el sitio no tiene la contraseña guardada, conéctate antes a él.
          </li>
        </ul>
        <h4>Velocidad</h4>
        <p>
          En <b>Ajustes</b> eliges cuántos archivos se copian a la vez y la velocidad máxima de subida
          y de bajada.
        </p>
      </>
    ),
  },
  {
    title: "Editar, borrar y permisos",
    body: (
      <>
        <p>Pulsa con el botón derecho sobre un archivo para ver todo lo que puedes hacer con él.</p>
        <h4>Editar un archivo del servidor</h4>
        <p>
          <b>Editar</b> abre una copia en tu editor. Cuando la guardas, el programa te ofrece subir los
          cambios. En la pestaña <b>Edición</b>, abajo, puedes elegir otro editor.
        </p>
        <h4>Borrar</h4>
        <p>
          Lo que borras en este equipo va a la papelera.{" "}
          <b>Lo que borras en el servidor no se puede recuperar.</b>
        </p>
        <h4>Permisos</h4>
        <p>
          <b>Permisos</b> cambia quién puede leer, escribir o ejecutar un archivo del servidor. En una
          carpeta se puede aplicar también a todo su contenido.
        </p>
      </>
    ),
  },
  {
    title: "Sincronizar carpetas",
    body: (
      <>
        <p>
          <b>Sincronizar</b> compara la carpeta abierta en este equipo con la abierta en el servidor.
          Comprueba primero que son las que quieres.
        </p>
        <ul>
          <li>
            <b>Subir cambios:</b> el servidor queda como este equipo.
          </li>
          <li>
            <b>Bajar cambios:</b> este equipo queda como el servidor.
          </li>
          <li>
            <b>En los dos sentidos:</b> gana la versión más reciente y no se borra nada.
          </li>
        </ul>
        <p>
          Antes de copiar ves la lista de cambios y puedes quitar los que no quieras. Los borrados
          salen sin marcar.
        </p>
      </>
    ),
  },
  {
    title: "Sitios y contraseñas",
    body: (
      <>
        <p>
          Las contraseñas de los sitios se guardan en el Administrador de credenciales de Windows,
          cifradas con tu cuenta. <b>Olvidarla</b> borra la de un sitio.
        </p>
        <h4>Llevar los sitios a otro equipo</h4>
        <ol>
          <li>
            Pulsa <b>Exportar…</b>, debajo de la lista de sitios, y guarda el archivo.
          </li>
          <li>
            En el otro equipo, pulsa <b>Importar…</b> y elige ese archivo.
          </li>
        </ol>
        <p>
          El archivo no lleva contraseñas, porque cualquiera que lo abriera podría leerlas. Se piden al
          conectar por primera vez.
        </p>
        <h4>Venir de FileZilla</h4>
        <p>
          <b>Importar…</b> encuentra los sitios de FileZilla si está en este equipo. Trae también las
          contraseñas, salvo que FileZilla use una contraseña maestra. Los sitios de tipo FTP se
          importan como FTPS. Si un servidor no admite cifrado, cambia el protocolo de ese sitio.
        </p>
      </>
    ),
  },
  {
    title: "Teclas",
    body: (
      <table className="keys">
        <tbody>
          {[
            ["Ctrl+T", "Pestaña nueva"],
            ["Ctrl+W", "Cerrar la pestaña"],
            ["Ctrl+Tab", "Ir a la pestaña siguiente"],
            ["Ctrl+F", "Filtrar los archivos del panel"],
            ["Ctrl+A", "Seleccionar todo"],
            ["Intro", "Abrir la carpeta o copiar el archivo al otro lado"],
            ["Retroceso", "Subir un nivel"],
            ["F1", "Abrir este manual"],
            ["F2", "Cambiar el nombre"],
            ["F5", "Actualizar"],
            ["Supr", "Borrar"],
          ].map(([key, action]) => (
            <tr key={key}>
              <th scope="row">
                <Key>{key}</Key>
              </th>
              <td>{action}</td>
            </tr>
          ))}
        </tbody>
      </table>
    ),
  },
  {
    title: "Si algo falla",
    body: (
      <>
        <h4>No conecta</h4>
        <p>
          Revisa el servidor, el puerto y el protocolo. Lo habitual es el puerto 22 en SFTP, 21 en FTP
          y FTPS, y 990 en FTPS implícito. Si el resto está bien, puede que la red o un cortafuegos
          bloquee ese puerto.
        </p>
        <h4>No acepta la contraseña</h4>
        <p>
          Escríbela otra vez en el sitio y pulsa <b>Guardar y conectar</b>.
        </p>
        <h4>Un archivo no se puede subir o borrar</h4>
        <p>
          Suele ser un problema de permisos en el servidor. Pregunta a quien lo administra si tu usuario
          puede escribir en esa carpeta.
        </p>
        <h4>Ver qué ha pasado</h4>
        <p>
          La pestaña <b>Registro</b>, abajo, muestra los pasos de la conexión. Copia ese texto si
          necesitas pedir ayuda.
        </p>
      </>
    ),
  },
];

export function ManualDialog({ onClose }: { onClose: () => void }) {
  const [chapter, setChapter] = useState(0);
  const text = useRef<HTMLElement>(null);
  const { title, body } = CHAPTERS[chapter]!;
  useEffect(() => text.current?.scrollTo({ top: 0 }), [chapter]);
  return (
    <Modal title="Manual" wide onClose={onClose}>
      <div className="manual">
        <nav aria-label="Capítulos">
          {CHAPTERS.map((c, i) => (
            <button
              key={c.title}
              type="button"
              autoFocus={i === 0}
              aria-current={i === chapter ? "page" : undefined}
              onClick={() => setChapter(i)}
            >
              {c.title}
            </button>
          ))}
        </nav>
        <article ref={text} tabIndex={0} aria-label={title}>
          <h3>{title}</h3>
          {body}
        </article>
      </div>
      <div className="actions">
        <button type="button" onClick={onClose}>
          Cerrar
        </button>
      </div>
    </Modal>
  );
}

export function UpdateDialog(props: { version: string; onClose: (silence: boolean) => void }) {
  const [silence, setSilence] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [current, setCurrent] = useState("");

  useEffect(() => {
    void api.about().then((about) => setCurrent(about.version));
  }, []);

  const download = async () => {
    try {
      await api.openDownloads();
      props.onClose(silence);
    } catch (e) {
      setError(errorText(e));
    }
  };

  return (
    <Modal title="Hay una versión nueva" onClose={() => props.onClose(silence)}>
      <p>
        Ya puedes descargar la versión <strong>{props.version}</strong>. Ahora usas la {current}.
      </p>
      <p>Tus sitios, contraseñas y ajustes se conservan al cambiar de versión.</p>
      <label className="check">
        <input type="checkbox" checked={silence} onChange={(e) => setSilence(e.target.checked)} />
        No volver a mostrar este mensaje para esta versión
      </label>
      {error && (
        <p className="notice error" role="alert">
          {error}
        </p>
      )}
      <div className="actions">
        <button type="button" onClick={() => props.onClose(silence)}>
          Ahora no
        </button>
        <button type="button" className="primary" autoFocus onClick={() => void download()}>
          Ver la descarga
        </button>
      </div>
    </Modal>
  );
}

export function AboutDialog({ onClose }: { onClose: () => void }) {
  const [about, setAbout] = useState<About | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [found, setFound] = useState(false);

  useEffect(() => {
    void api.about().then(setAbout);
  }, []);

  const run = (action: () => Promise<void>) =>
    void action().catch((e: unknown) => setStatus(errorText(e)));

  const check = async () => {
    setStatus("Comprobando…");
    try {
      const version = await newVersion(about!.version);
      setFound(version !== null);
      setStatus(version ? `Hay una versión nueva: ${version}` : "No hay ninguna versión más nueva.");
    } catch {
      setStatus("No se ha podido comprobar. Revisa la conexión a internet.");
    }
  };

  return (
    <Modal title="Cliente FTP" onClose={onClose}>
      <p>
        Versión {about?.version}. Copia y sincroniza archivos por FTP, FTPS y SFTP.
      </p>
      <p className="publisher">{PUBLISHER}</p>
      <div className="about-row">
        <button type="button" disabled={!about} onClick={() => void check()}>
          Buscar versión nueva
        </button>
        <button type="button" onClick={() => run(api.openWebsite)}>
          Código en GitHub
        </button>
      </div>
      {status && (
        <div className="about-row status" role="status">
          {status}
          {found && (
            <button type="button" className="primary" onClick={() => run(api.openDownloads)}>
              Ver la descarga
            </button>
          )}
        </div>
      )}
      <h3>Tus datos</h3>
      <p>
        Los sitios y los ajustes están solo en este equipo. Las contraseñas las guarda el Administrador
        de credenciales de Windows.
      </p>
      <p className="data-dir">{about?.dataDir}</p>
      <div className="about-row">
        <button type="button" onClick={() => run(api.openDataDir)}>
          Abrir la carpeta de datos
        </button>
      </div>
      <h3>Componentes de terceros</h3>
      <p className="hint">
        Tauri, Tokio, rustls y roxmltree (MIT o Apache 2.0), russh y russh-sftp (Apache 2.0), suppaftp
        (MIT o Apache 2.0), React y TanStack Virtual (MIT).
      </p>
      <div className="actions">
        <button type="button" autoFocus onClick={onClose}>
          Cerrar
        </button>
      </div>
    </Modal>
  );
}
