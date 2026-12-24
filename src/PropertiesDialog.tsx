import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { api, asError, errorText, newTask, type Access, type Entry, type Size } from "./api";
import { Modal } from "./Dialogs";
import { bytes, count, exactly } from "./format";
import type { Side } from "./paths";

interface Props {
  tab: number;
  side: Side;
  dir: string;
  entries: Entry[];
  onClose: () => void;
}

const KINDS: Record<Entry["kind"], string> = { dir: "Carpeta", file: "Archivo", link: "Enlace" };

export function PropertiesDialog({ tab, side, dir, entries, onClose }: Props) {
  const only = entries.length === 1 ? entries[0]! : null;
  const [size, setSize] = useState<Size | null>(null);
  const [measuring, setMeasuring] = useState(true);
  const [access, setAccess] = useState<Access | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const task = newTask();
    let current = true;
    const heard = listen<Size & { task: number }>("measured", ({ payload }) => {
      if (current && payload.task === task) setSize(payload);
    });
    void api
      .measure(task, tab, side, dir, entries.map((e) => e.name))
      .then((total) => {
        if (current) setSize(total);
      })
      .catch((e: unknown) => {
        if (current && asError(e).kind !== "cancelled") setError(errorText(e));
      })
      .finally(() => {
        if (current) setMeasuring(false);
      });
    return () => {
      current = false;
      void api.cancelTask(task);
      void heard.then((f) => f());
    };
  }, [tab, side, dir, entries]);

  useEffect(() => {
    if (side !== "local" || !only) return;
    // Solo Windows tiene estos permisos: si no se pueden leer, no se enseñan.
    void api.localAccess(dir, only.name).then(setAccess, () => {});
  }, [side, dir, only]);

  const inside = size && (!only || only.kind !== "file");
  // Al medir se cuenta también la propia carpeta.
  const dirs = size ? size.dirs - (only?.kind === "dir" ? 1 : 0) : 0;
  return (
    <Modal
      title={only ? only.name : count(entries.length, "elemento", "elementos")}
      onClose={onClose}
    >
      <dl className="properties">
        {only && (
          <>
            <dt>Tipo</dt>
            <dd>{only.isLink ? "Enlace" : KINDS[only.kind]}</dd>
          </>
        )}
        <dt>Está en</dt>
        <dd>{dir}</dd>
        <dt>Tamaño</dt>
        <dd role="status">
          {size && `${bytes(size.bytes)} (${size.bytes.toLocaleString("es-ES")} bytes)`}
          {measuring && (size ? " y contando…" : "Calculando…")}
        </dd>
        {inside && (
          <>
            <dt>Contiene</dt>
            <dd>
              {count(size.files, "archivo", "archivos")} y {count(Math.max(0, dirs), "carpeta", "carpetas")}
              {size.unread > 0 &&
                `. ${count(size.unread, "carpeta no se ha podido leer", "carpetas no se han podido leer")}`}
            </dd>
          </>
        )}
        {only && only.modified !== null && (
          <>
            <dt>Modificado</dt>
            <dd>{exactly(only.modified)}</dd>
          </>
        )}
        {only?.permissions && (
          <>
            <dt>Permisos</dt>
            <dd>{only.permissions}</dd>
          </>
        )}
        {access?.owner && (
          <>
            <dt>Propietario</dt>
            <dd>{access.owner}</dd>
          </>
        )}
      </dl>
      {access && (
        <>
          <h3>Permisos de Windows</h3>
          {access.rules.length === 0 ? (
            <p className="hint">No hay ninguna regla.</p>
          ) : (
            <div className="access">
              <table>
                <thead>
                  <tr>
                    <th scope="col">Quién</th>
                    <th scope="col">Puede</th>
                    <th scope="col">Origen</th>
                  </tr>
                </thead>
                <tbody>
                  {access.rules.map((rule, i) => (
                    <tr key={i}>
                      <td>{rule.who}</td>
                      <td>{rule.allow ? rule.rights : `Denegado: ${rule.rights}`}</td>
                      <td>{rule.inherited ? "Heredado" : "Propio"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}
      {error && (
        <p className="notice error" role="alert">
          {error}
        </p>
      )}
      <div className="actions">
        <button type="button" autoFocus onClick={onClose}>
          Cerrar
        </button>
      </div>
    </Modal>
  );
}
