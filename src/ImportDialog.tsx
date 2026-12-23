import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState, type FormEvent } from "react";
import { api, errorText, type Imported } from "./api";
import { Modal, NameList } from "./Dialogs";
import { count } from "./format";

interface Props {
  onImported: () => void;
  onClose: () => void;
}

export function ImportDialog({ onImported, onClose }: Props) {
  // `undefined` mientras se busca.
  const [filezilla, setFilezilla] = useState<string | null | undefined>(undefined);
  const [result, setResult] = useState<Imported | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Archivo cifrado que espera su clave.
  const [locked, setLocked] = useState<string | null>(null);
  const [key, setKey] = useState("");
  const [working, setWorking] = useState(false);

  useEffect(() => {
    void api.filezillaFile().then(setFilezilla);
  }, []);

  const bring = async (path: string, key: string | null = null) => {
    setError(null);
    setWorking(true);
    try {
      const imported = await api.importSites(path, key);
      if (!imported) return setLocked(path);
      setResult(imported);
      onImported();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setWorking(false);
    }
  };
  const pick = async () => {
    const path = await open({
      title: "Elige el archivo de sitios",
      multiple: false,
      directory: false,
      filters: [{ name: "Sitios exportados o de FileZilla", extensions: ["json", "xml"] }],
    });
    if (path) await bring(path);
  };

  if (result) {
    const { added, repeated, withoutPassword, unknown } = result;
    return (
      <Modal
        title={added > 0 ? count(added, "sitio importado", "sitios importados") : "No hay sitios nuevos"}
        onClose={onClose}
      >
        {repeated > 0 && <p>{count(repeated, "sitio ya estaba", "sitios ya estaban")} en la lista.</p>}
        {withoutPassword.length > 0 && (
          <>
            <p>Estos no traen contraseña. Se pedirá al conectar:</p>
            <NameList names={withoutPassword} />
          </>
        )}
        {unknown.length > 0 && (
          <>
            <p>Estos no se han podido importar porque no son FTP, FTPS ni SFTP:</p>
            <NameList names={unknown} />
          </>
        )}
        <div className="actions">
          <button type="button" className="primary" autoFocus onClick={onClose}>
            Cerrar
          </button>
        </div>
      </Modal>
    );
  }

  if (locked) {
    const submit = (event: FormEvent) => {
      event.preventDefault();
      void bring(locked, key);
    };
    return (
      <Modal title="El archivo está protegido" onClose={onClose}>
        <form className="form" onSubmit={submit}>
          <label>
            Clave con la que se exportó
            <input
              autoFocus
              required
              type="password"
              autoComplete="off"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
          </label>
          {error && (
            <p className="notice error" role="alert">
              {error}
            </p>
          )}
          <div className="actions">
            <button type="button" onClick={onClose}>
              Cancelar
            </button>
            <button type="submit" className="primary" disabled={working}>
              {working ? "Abriendo…" : "Importar"}
            </button>
          </div>
        </form>
      </Modal>
    );
  }

  return (
    <Modal title="Importar sitios" onClose={onClose}>
      <p>
        {filezilla
          ? "FileZilla está en este equipo. Puedes traer sus sitios con sus contraseñas, o elegir un archivo."
          : "Elige un archivo exportado desde este programa o desde FileZilla."}
      </p>
      <p className="hint">Los sitios que ya tienes no se repiten ni se cambian.</p>
      {error && (
        <p className="notice error" role="alert">
          {error}
        </p>
      )}
      <div className="actions">
        <button type="button" onClick={onClose}>
          Cancelar
        </button>
        <button type="button" className={filezilla ? undefined : "primary"} onClick={() => void pick()}>
          Elegir un archivo…
        </button>
        {filezilla && (
          <button type="button" className="primary" onClick={() => void bring(filezilla)}>
            Importar de FileZilla
          </button>
        )}
      </div>
    </Modal>
  );
}
