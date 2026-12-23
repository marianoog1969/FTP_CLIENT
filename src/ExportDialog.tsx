import { save } from "@tauri-apps/plugin-dialog";
import { useState, type FormEvent } from "react";
import { api, errorText } from "./api";
import { Modal } from "./Dialogs";
import { count } from "./format";

/** La misma que exige el motor. */
const MIN_KEY = 10;

interface Props {
  onExported: (message: string) => void;
  onClose: () => void;
}

export function ExportDialog({ onExported, onClose }: Props) {
  const [withPasswords, setWithPasswords] = useState(false);
  const [key, setKey] = useState("");
  const [again, setAgain] = useState("");
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (withPasswords && key !== again) return setError("Las dos claves no son iguales.");
    setError(null);
    setWorking(true);
    try {
      const path = await save({
        title: "Exportar los sitios",
        defaultPath: "sitios-ftp.json",
        filters: [{ name: "Sitios", extensions: ["json"] }],
      });
      if (path) {
        const total = await api.exportSites(path, withPasswords ? key : null);
        const what = count(total, "sitio exportado", "sitios exportados");
        onExported(`${what}, ${withPasswords ? "con contraseñas cifradas" : "sin contraseñas"}.`);
        onClose();
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setWorking(false);
    }
  };

  return (
    <Modal title="Exportar los sitios" onClose={onClose}>
      <form className="form" onSubmit={(e) => void submit(e)}>
        <label className="check">
          <input
            type="radio"
            name="que"
            checked={!withPasswords}
            onChange={() => setWithPasswords(false)}
          />
          Sin contraseñas. Se pedirán al conectar.
        </label>
        <label className="check">
          <input type="radio" name="que" checked={withPasswords} onChange={() => setWithPasswords(true)} />
          Con contraseñas, protegidas con una clave.
        </label>
        {withPasswords && (
          <>
            <label>
              Clave del archivo
              <input
                autoFocus
                required
                type="password"
                autoComplete="new-password"
                minLength={MIN_KEY}
                value={key}
                onChange={(e) => setKey(e.target.value)}
              />
            </label>
            <label>
              Repite la clave
              <input
                required
                type="password"
                autoComplete="new-password"
                value={again}
                onChange={(e) => setAgain(e.target.value)}
              />
            </label>
            <p className="hint">
              Al menos {MIN_KEY} caracteres. Hará falta para importar el archivo, y si se olvida no se
              puede recuperar.
            </p>
          </>
        )}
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
            {working ? "Exportando…" : "Exportar…"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
