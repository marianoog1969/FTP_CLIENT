import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, errorText, type About } from "./api";
import { Modal } from "./Dialogs";
import { bytes } from "./format";
import { newVersion } from "./updates";

export const PUBLISHER = "Servicio de Informática CIS GUILLERMO MIRANDA - MURCIA";

const Key = ({ children }: { children: ReactNode }) => <kbd>{children}</kbd>;

const CHAPTERS: { title: string; body: ReactNode }[] = [
  {
    title: "Conectar",
    body: (
      <>
        <p>
          Al abrir el programa sale una bienvenida de dos segundos, que puedes saltar con un clic.
          Después salen tus sitios guardados, con los que has usado hace poco arriba. Haz
          doble clic en uno para conectar. El lápiz abre sus datos, por si hay que cambiarlos.
        </p>
        <h4>Un servidor nuevo</h4>
        <ol>
          <li>
            Pulsa <b>Nuevo sitio</b> y elige el protocolo que te haya dado quien administra el servidor.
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
        <h4>Si se corta la conexión</h4>
        <p>
          Junto al nombre del servidor, un punto verde indica que hay conexión. Si se corta se pone rojo y
          sale un aviso, con el que puedes volver a conectar o ver qué ha pasado en el registro.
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
        <p>
          El árbol del servidor empieza en la carpeta del sitio. Si sales de ella, enseña todas las del
          servidor.
        </p>
        <p>
          En <b>Más</b> están las órdenes que se usan menos: crear una carpeta, actualizar, ver u ocultar
          el árbol y las carpetas favoritas.
        </p>
        <h4>Encontrar un archivo</h4>
        <p>
          <b>Filtrar</b>, o <Key>Ctrl+F</Key>, deja a la vista solo los archivos de la carpeta abierta con
          ese nombre. Puedes usar comodines, como <code>*.jpg</code>. <b>Buscar</b>, o{" "}
          <Key>Ctrl+Mayús+F</Key>, mira también en las subcarpetas.
        </p>
        <h4>Copiar y pegar</h4>
        <p>
          <Key>Ctrl+C</Key> en un panel y <Key>Ctrl+V</Key> en el otro hacen lo mismo que <b>Subir</b> o{" "}
          <b>Bajar</b>.
        </p>
        <h4>Llevar archivos al escritorio</h4>
        <p>
          Arrastra lo que quieras del panel del servidor y suéltalo en el escritorio o en una carpeta
          abierta en el Explorador. Se baja allí.
        </p>
        <h4>Favoritas</h4>
        <p>
          En el menú <b>Más</b> puedes guardar la carpeta abierta y volver a las que ya tengas. Cada sitio
          tiene las suyas.
        </p>
      </>
    ),
  },
  {
    title: "Transferencias",
    body: (
      <>
        <p>
          La barra de abajo muestra cuánto falta y a qué velocidad se copia. Pulsa <b>Transferencias</b> para
          ver cada una y pausarla, reanudarla o cancelarla. Si alguna falla, sale un aviso arriba.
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
          y de bajada. También, si Windows te avisa al terminar una transferencia larga mientras usas
          otro programa.
        </p>
        <h4>Historial</h4>
        <p>
          La pestaña <b>Historial</b> guarda lo que se ha copiado, también otros días. Se puede buscar y
          exportar para abrirlo en Excel.
        </p>
      </>
    ),
  },
  {
    title: "Ver, editar y borrar",
    body: (
      <>
        <p>Pulsa con el botón derecho sobre un archivo para ver todo lo que puedes hacer con él.</p>
        <h4>Ver sin bajar</h4>
        <p>
          <Key>Espacio</Key> enseña una imagen o un texto sin descargarlo. <Key>Alt+Intro</Key> abre las
          propiedades, con lo que ocupa una carpeta entera.
        </p>
        <h4>Archivos ZIP</h4>
        <p>
          En este equipo, <b>Comprimir en ZIP</b> junta lo seleccionado en un archivo y{" "}
          <b>Descomprimir</b> lo abre en una carpeta nueva. En el servidor no se puede: baja antes el
          archivo.
        </p>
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
          carpeta se puede aplicar también a todo su contenido. Los de este equipo se ven en{" "}
          <b>Propiedades</b> o en la columna Permisos.
        </p>
      </>
    ),
  },
  {
    title: "Comparar y sincronizar",
    body: (
      <>
        <p>
          <b>Comparar</b>, entre los dos paneles, señala en qué se diferencian las carpetas abiertas. No
          mira dentro de las subcarpetas ni cambia nada.
        </p>
        <ul>
          <li>
            <b>+</b> solo está en ese lado.
          </li>
          <li>
            <b>↑</b> es más reciente que el del otro lado.
          </li>
          <li>
            <b>↓</b> es más antiguo.
          </li>
          <li>
            <b>≠</b> es distinto.
          </li>
        </ul>
        <h4>Sincronizar</h4>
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
        <h4>Programarla</h4>
        <p>
          <b>Programar…</b>, en esa misma ventana, la repite a una hora o cada cierto tiempo. Se
          prepara en cuatro pasos y el último resume lo que va a hacer. El reloj
          de arriba enseña todas las que hay y cómo fue la última vez.
        </p>
        <ul>
          <li>El sitio necesita tener la contraseña guardada.</li>
          <li>
            Se hacen aunque el programa esté cerrado. El equipo tiene que estar encendido y con tu
            sesión iniciada, aunque esté bloqueada. Las que se pasen se hacen en cuanto se pueda.
          </li>
          <li>
            Si una falla con el programa cerrado, Windows te avisa la primera vez. Lo que se copió está
            en el historial.
          </li>
          <li>
            Si cambias el programa de carpeta, ábrelo una vez para que Windows sepa dónde está. Antes
            de borrarlo, quita la marca <b>Hacerlas también con el programa cerrado</b>.
          </li>
          <li>No reemplaza los archivos del destino que sean más recientes.</li>
        </ul>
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
        <h4>Ordenarlos</h4>
        <p>
          Escribe una <b>Carpeta</b> en cada sitio para agruparlos en la lista. Con un <b>color</b>
          reconocerás su pestaña y su nombre de un vistazo.
        </p>
        <h4>Solo lectura</h4>
        <p>
          En un sitio de <b>solo lectura</b> se puede ver y bajar, pero no subir, borrar ni cambiar
          nada. Sirve para no tocar un servidor por error.
        </p>
        <h4>Lista común</h4>
        <p>
          En <b>Ajustes</b> se elige una carpeta de red donde guardar los sitios que comparte todo el
          equipo. Las contraseñas no van en ella: cada persona escribe la suya una vez.
        </p>
        <h4>Llevar los sitios a otro equipo</h4>
        <ol>
          <li>
            Pulsa <b>Exportar…</b>, encima de los sitios, y guarda el archivo.
          </li>
          <li>
            En el otro equipo, pulsa <b>Importar…</b> y elige ese archivo.
          </li>
        </ol>
        <p>
          Puedes exportar también las contraseñas. En ese caso el archivo va cifrado con una clave que
          eliges y que hará falta para importarlo.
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
            ["Ctrl+Mayús+F", "Buscar en las subcarpetas"],
            ["Ctrl+A", "Seleccionar todo"],
            ["Ctrl+C", "Copiar"],
            ["Ctrl+V", "Pegar lo copiado en el otro panel"],
            ["Espacio", "Vista previa"],
            ["Alt+Intro", "Propiedades"],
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
        <p>
          Si en tu red hace falta un proxy para salir, escríbelo en <b>Ajustes</b>. Los servidores de
          dentro de la red pueden necesitar <b>Conectar sin pasar por el proxy</b>, en su sitio.
        </p>
        <h4>No acepta la contraseña</h4>
        <p>
          Abre el sitio con el lápiz, escríbela otra vez y pulsa <b>Guardar y conectar</b>.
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

interface UpdateProps {
  version: string;
  /** Hay archivos editados sin subir, que se perderían de vista al reiniciar. */
  unsaved: boolean;
  onClose: (silence: boolean) => void;
}

export function UpdateDialog({ version, unsaved, onClose }: UpdateProps) {
  const [silence, setSilence] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [current, setCurrent] = useState("");
  const [state, setState] = useState<"idle" | "working" | "ready">("idle");
  const [progress, setProgress] = useState({ done: 0, total: 0 });

  useEffect(() => {
    void api.about().then((about) => setCurrent(about.version));
    const stop = listen<typeof progress>("update", ({ payload }) => setProgress(payload));
    return () => void stop.then((f) => f());
  }, []);

  const attempt = async (action: () => Promise<void>) => {
    setError(null);
    try {
      await action();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    }
  };
  const install = async () => {
    setState("working");
    setState((await attempt(api.installUpdate)) ? "ready" : "idle");
  };
  const close = () => state !== "working" && onClose(silence);
  const problem = error && (
    <p className="notice error" role="alert">
      {error}
    </p>
  );

  if (state === "ready") {
    return (
      <Modal title={`La versión ${version} está lista`} onClose={close}>
        <p>
          Se usará al volver a abrir el programa. Al reiniciar, lo que se esté copiando queda en pausa.
        </p>
        {unsaved && (
          <p className="notice warn">
            Hay archivos editados con cambios sin subir. Súbelos antes de reiniciar.
          </p>
        )}
        {problem}
        <div className="actions">
          <button type="button" onClick={close}>
            Más tarde
          </button>
          <button
            type="button"
            className="primary"
            autoFocus
            disabled={unsaved}
            onClick={() => void attempt(api.restart)}
          >
            Reiniciar
          </button>
        </div>
      </Modal>
    );
  }
  return (
    <Modal title="Hay una versión nueva" onClose={close}>
      <p>
        Ya puedes pasar a la versión <strong>{version}</strong>. Ahora usas la {current}.
      </p>
      <p>Tus sitios, contraseñas y ajustes se conservan al cambiar de versión.</p>
      {state === "working" ? (
        <p role="status">
          Descargando…{" "}
          {progress.total > 0 && `${bytes(progress.done)} de ${bytes(progress.total)}`}
        </p>
      ) : (
        <label className="check">
          <input type="checkbox" checked={silence} onChange={(e) => setSilence(e.target.checked)} />
          No volver a mostrar este mensaje para esta versión
        </label>
      )}
      {problem}
      <div className="actions">
        {error && (
          <button type="button" className="first" onClick={() => void attempt(api.openDownloads)}>
            Ver la descarga
          </button>
        )}
        <button type="button" disabled={state === "working"} onClick={close}>
          Ahora no
        </button>
        <button
          type="button"
          className="primary"
          autoFocus
          disabled={state === "working"}
          onClick={() => void install()}
        >
          {state === "working" ? "Actualizando…" : "Actualizar"}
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
        Tauri, Tokio, rustls, roxmltree, suppaftp, ureq, argon2, png y jiff (MIT o Apache 2.0, o MIT o
        Unlicense), russh, russh-sftp y ring (Apache 2.0), zip, React y TanStack Virtual (MIT).
      </p>
      <div className="actions">
        <button type="button" autoFocus onClick={onClose}>
          Cerrar
        </button>
      </div>
    </Modal>
  );
}
