import { useEffect, useRef, useState, type ReactNode } from "react";
import { errorText, type OnConflict, type Prepared, type Untrusted } from "./api";
import { count } from "./format";

function Modal({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-labelledby="dialog-title"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="dialog-title">{title}</h2>
      {children}
    </dialog>
  );
}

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
  const shown = conflicts.slice(0, 6);
  return (
    <Modal
      title={conflicts.length === 1 ? "Ya existe un archivo en el destino" : `Ya existen ${conflicts.length} archivos en el destino`}
      onClose={() => props.onAnswer(null)}
    >
      <ul>
        {shown.map((name, i) => (
          <li key={i}>{name}</li>
        ))}
        {conflicts.length > shown.length && <li>y {conflicts.length - shown.length} más</li>}
      </ul>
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

export function NewFolderDialog(props: { onCreate: (name: string) => Promise<void>; onClose: () => void }) {
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  return (
    <Modal title="Nueva carpeta" onClose={props.onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          props.onCreate(name.trim()).catch((e) => setError(errorText(e)));
        }}
      >
        <label>
          Nombre
          <input autoFocus required value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        {error && (
          <p className="notice error" role="alert">
            {error}
          </p>
        )}
        <div className="actions">
          <button type="button" onClick={props.onClose}>
            Cancelar
          </button>
          <button type="submit" className="primary">
            Crear carpeta
          </button>
        </div>
      </form>
    </Modal>
  );
}
