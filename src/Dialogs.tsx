import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { errorText, type OnConflict, type Prepared, type Scope, type Untrusted } from "./api";
import { count } from "./format";

interface ModalProps {
  title: string;
  wide?: boolean;
  onClose: () => void;
  children: ReactNode;
}

/** Cuelga de la página y no de su pestaña: una pestaña oculta también puede tener que preguntar. */
export function Modal({ title, wide, onClose, children }: ModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return createPortal(
    <dialog
      ref={ref}
      aria-label={title}
      className={wide ? "wide" : undefined}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2>{title}</h2>
      {children}
    </dialog>,
    document.body,
  );
}

const ErrorNote = ({ text }: { text: string | null }) =>
  text && (
    <p className="notice error" role="alert">
      {text}
    </p>
  );

export function TrustDialog(props: { info: Untrusted; onAccept: () => void; onReject: () => void }) {
  const { info } = props;
  const what = info.subject === "certificate" ? "certificado" : "clave";
  const changed = info.previous !== null;
  return (
    <Modal
      title={changed ? `La identidad de ${info.host} ha cambiado` : `¿Confías en ${info.host}?`}
      onClose={props.onReject}
    >
      {changed ? (
        <p>
          Este servidor presenta {what === "clave" ? "una clave distinta de la" : "un certificado distinto del"}{" "}
          que aceptaste. Puede ser una renovación, o alguien que intercepta la conexión. Confírmalo con
          quien administra el servidor antes de seguir.
        </p>
      ) : (
        <p>
          Es la primera vez que te conectas o {what === "clave" ? "su clave no se conoce" : "Windows no reconoce su certificado"}.
          Compara esta huella con la que te haya dado quien administra el servidor.
        </p>
      )}
      <p>{info.detail}</p>
      <dl>
        {changed && (
          <>
            <dt>Huella anterior</dt>
            <dd>{info.previous}</dd>
          </>
        )}
        <dt>{changed ? "Huella nueva" : "Huella"}</dt>
        <dd>{info.fingerprint}</dd>
      </dl>
      <div className="actions">
        <button type="button" autoFocus onClick={props.onReject}>
          No conectar
        </button>
        <button type="button" className={changed ? "danger" : "primary"} onClick={props.onAccept}>
          {changed ? "Aceptar la nueva y conectar" : "Confiar y conectar"}
        </button>
      </div>
    </Modal>
  );
}

export function ConflictDialog(props: {
  prepared: Prepared;
  onAnswer: (choice: OnConflict | null) => void;
}) {
  const { conflicts, files } = props.prepared;
  return (
    <Modal
      title={conflicts.length === 1 ? "Ya existe un archivo en el destino" : `Ya existen ${conflicts.length} archivos en el destino`}
      onClose={() => props.onAnswer(null)}
    >
      <NameList names={conflicts} />
      <p>La transferencia tiene {count(files, "archivo", "archivos")} en total.</p>
      <div className="actions">
        <button type="button" autoFocus onClick={() => props.onAnswer(null)}>
          Cancelar
        </button>
        {files > conflicts.length && (
          <button type="button" onClick={() => props.onAnswer("skip")}>
            Copiar solo los nuevos
          </button>
        )}
        <button type="button" className="danger" onClick={() => props.onAnswer("overwrite")}>
          Reemplazar
        </button>
      </div>
    </Modal>
  );
}

/** Lanza la acción de un formulario y enseña su error dentro del propio diálogo. */
function useSubmit(action: () => Promise<void>) {
  const [error, setError] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const submit = async (event?: FormEvent) => {
    event?.preventDefault();
    setWorking(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(errorText(e));
      setWorking(false);
    }
  };
  return { error, working, submit };
}

export function NameDialog(props: {
  title: string;
  action: string;
  initial?: string;
  /** El nombre propuesto se puede aceptar tal cual. */
  keepName?: boolean;
  onSubmit: (name: string) => Promise<void>;
  onClose: () => void;
}) {
  const { initial = "" } = props;
  const [name, setName] = useState(initial);
  const { error, working, submit } = useSubmit(() => props.onSubmit(name.trim()));
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    // Como en el Explorador, se deja marcado el nombre sin la extensión.
    const dot = initial.lastIndexOf(".");
    input.current?.focus();
    input.current?.setSelectionRange(0, dot > 0 ? dot : initial.length);
  }, [initial]);
  return (
    <Modal title={props.title} onClose={props.onClose}>
      <form onSubmit={(e) => void submit(e)}>
        <label>
          Nombre
          <input
            ref={input}
            required
            spellCheck={false}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <ErrorNote text={error} />
        <div className="actions">
          <button type="button" onClick={props.onClose}>
            Cancelar
          </button>
          <button type="submit" className="primary" disabled={working || (!props.keepName && name.trim() === initial)}>
            {props.action}
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function ConfirmDialog(props: {
  title: string;
  action: string;
  danger?: boolean;
  children: ReactNode;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <Modal title={props.title} onClose={props.onClose}>
      {props.children}
      <div className="actions">
        <button type="button" autoFocus onClick={props.onClose}>
          Cancelar
        </button>
        <button type="button" className={props.danger ? "danger" : "primary"} onClick={props.onConfirm}>
          {props.action}
        </button>
      </div>
    </Modal>
  );
}

export function NameList({ names }: { names: string[] }) {
  const shown = names.slice(0, 6);
  return (
    <ul>
      {shown.map((name, i) => (
        <li key={i}>{name}</li>
      ))}
      {names.length > shown.length && <li>y {names.length - shown.length} más</li>}
    </ul>
  );
}

export function ProblemsDialog(props: { title: string; problems: string[]; onClose: () => void }) {
  return (
    <Modal title={props.title} onClose={props.onClose}>
      <ul className="problems">
        {props.problems.map((text, i) => (
          <li key={i}>{text}</li>
        ))}
      </ul>
      <div className="actions">
        <button type="button" autoFocus onClick={props.onClose}>
          Cerrar
        </button>
      </div>
    </Modal>
  );
}

export function PasswordDialog(props: {
  site: string;
  usesKey: boolean;
  error: string | null;
  onSubmit: (password: string, remember: boolean) => void;
  onClose: () => void;
}) {
  const [password, setPassword] = useState("");
  const [remember, setRemember] = useState(false);
  return (
    <Modal title={`Conectar con ${props.site}`} onClose={props.onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          props.onSubmit(password, remember);
        }}
      >
        <ErrorNote text={props.error} />
        <label>
          {props.usesKey ? "Frase de paso de la clave" : "Contraseña"}
          <input
            autoFocus
            type="password"
            autoComplete="off"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </label>
        <label className="check">
          <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
          Guardarla en el almacén de credenciales de Windows
        </label>
        <div className="actions">
          <button type="button" onClick={props.onClose}>
            Cancelar
          </button>
          <button type="submit" className="primary">
            Conectar
          </button>
        </div>
      </form>
    </Modal>
  );
}

const GROUPS = ["Propietario", "Grupo", "Otros"];
const RIGHTS = [
  { bit: 4, label: "Leer" },
  { bit: 2, label: "Escribir" },
  { bit: 1, label: "Ejecutar" },
];

/** «rwxr-xr-x» como número; los permisos especiales (s, t) cuentan como ejecución. */
export function parsePermissions(text: string | null): number {
  if (!text || text.length < 9) return 0o644;
  return [...text.slice(0, 9)].reduce((mode, c) => mode * 2 + (c === "-" || c === "S" || c === "T" ? 0 : 1), 0);
}

export function PermissionsDialog(props: {
  names: string[];
  initial: number;
  hasFolders: boolean;
  onSubmit: (mode: number, scope: Scope) => Promise<void>;
  onClose: () => void;
}) {
  const octal = (mode: number) => mode.toString(8).padStart(3, "0");
  const [mode, setMode] = useState(props.initial);
  const [typed, setTyped] = useState(octal(props.initial));
  const [scope, setScope] = useState<Scope>("selected");
  const { error, working, submit } = useSubmit(() => props.onSubmit(mode, scope));
  const change = (next: number) => {
    setMode(next);
    setTyped(octal(next));
  };
  return (
    <Modal
      title={props.names.length === 1 ? `Permisos de ${props.names[0]}` : `Permisos de ${props.names.length} elementos`}
      onClose={props.onClose}
    >
      <form onSubmit={(e) => void submit(e)}>
        <table className="rights">
          <thead>
            <tr>
              <td />
              {RIGHTS.map((r) => (
                <th key={r.bit} scope="col">
                  {r.label}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {GROUPS.map((group, i) => (
              <tr key={group}>
                <th scope="row">{group}</th>
                {RIGHTS.map((right) => {
                  const bit = right.bit << (3 * (2 - i));
                  return (
                    <td key={right.bit}>
                      <input
                        type="checkbox"
                        aria-label={`${group}: ${right.label}`}
                        checked={(mode & bit) !== 0}
                        onChange={() => change(mode ^ bit)}
                      />
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
        <label className="octal">
          Valor numérico
          <input
            required
            pattern="[0-7]{3}"
            title="Tres cifras del 0 al 7"
            maxLength={3}
            value={typed}
            onChange={(e) => {
              setTyped(e.target.value);
              if (/^[0-7]{3}$/.test(e.target.value)) setMode(parseInt(e.target.value, 8));
            }}
          />
        </label>
        {props.hasFolders && (
          <label>
            Aplicar a
            <select value={scope} onChange={(e) => setScope(e.target.value as Scope)}>
              <option value="selected">Solo lo seleccionado</option>
              <option value="files">Todos los archivos que contiene</option>
              <option value="dirs">La carpeta y sus subcarpetas</option>
              <option value="all">Todo: archivos y carpetas</option>
            </select>
          </label>
        )}
        <ErrorNote text={error} />
        <div className="actions">
          <button type="button" onClick={props.onClose}>
            Cancelar
          </button>
          <button type="submit" className="primary" disabled={working}>
            {working ? "Aplicando…" : "Aplicar"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
