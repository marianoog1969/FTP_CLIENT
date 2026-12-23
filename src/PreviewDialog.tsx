import { useEffect, useState } from "react";
import { api, errorText, type Preview } from "./api";
import { Modal } from "./Dialogs";
import type { Side } from "./paths";

interface Props {
  tab: number;
  side: Side;
  dir: string;
  name: string;
  onClose: () => void;
}

export function PreviewDialog({ tab, side, dir, name, onClose }: Props) {
  const [preview, setPreview] = useState<Preview | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    api.preview(tab, side, dir, name).then(
      (found) => current && setPreview(found),
      (e: unknown) => current && setError(errorText(e)),
    );
    return () => {
      current = false;
    };
  }, [tab, side, dir, name]);

  return (
    <Modal title={name} wide onClose={onClose}>
      <div className="preview" aria-busy={!preview && !error}>
        {preview?.kind === "image" && (
          <img src={preview.url} alt={name} onError={() => setError("La imagen está dañada.")} />
        )}
        {preview?.kind === "text" && <pre tabIndex={0}>{preview.text}</pre>}
        {preview?.kind === "unknown" && !error && (
          <p className="hint">No hay vista previa para este tipo de archivo.</p>
        )}
        {!preview && !error && <p className="hint">Cargando…</p>}
        {error && (
          <p className="notice error" role="alert">
            {error}
          </p>
        )}
      </div>
      <div className="actions">
        {preview?.kind === "text" && preview.cut && (
          <p className="hint first">Es un archivo grande: solo se ve el principio.</p>
        )}
        <button
          type="button"
          autoFocus
          onClick={onClose}
          onKeyDown={(e) => {
            // La misma tecla que la abre, la cierra.
            if (e.key !== " ") return;
            e.preventDefault();
            onClose();
          }}
        >
          Cerrar
        </button>
      </div>
    </Modal>
  );
}
