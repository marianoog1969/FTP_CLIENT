import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, asError, errorText, type Comparison, type SyncItem, type SyncMode } from "./api";
import { Modal } from "./Dialogs";
import { bytes, count } from "./format";

export const SYNC_MODES: Record<SyncMode, { label: string; detail: string }> = {
  upload: { label: "Subir cambios", detail: "El servidor queda como este equipo." },
  download: { label: "Bajar cambios", detail: "Este equipo queda como el servidor." },
  both: { label: "En los dos sentidos", detail: "Gana la versión más reciente. No borra nada." },
};

const ACTIONS: Record<SyncItem["action"], string> = {
  upload: "Subir",
  download: "Bajar",
  deleteLocal: "Borrar aquí",
  deleteRemote: "Borrar en el servidor",
};

const REASONS: Record<SyncItem["reason"], string> = {
  missing: "Falta en el destino",
  newer: "Es más reciente",
  size: "Tamaño distinto",
  targetNewer: "Ojo: el destino es más reciente",
  extra: "No está en el origen",
};

const ROW = 26;

interface Props {
  tab: number;
  localDir: string;
  remoteDir: string;
  /** Solo se puede bajar. */
  readOnly: boolean;
  /** Falta si la conexión no es de un sitio guardado. */
  onSchedule?: (mode: SyncMode) => void;
  onClose: () => void;
}

const deletes = (item: SyncItem) => item.reason === "extra";

export function SyncDialog({ tab, localDir, remoteDir, readOnly, onSchedule, onClose }: Props) {
  const [mode, setMode] = useState<SyncMode>(readOnly ? "download" : "upload");
  const [found, setFound] = useState<Comparison | null>(null);
  const [chosen, setChosen] = useState<ReadonlySet<number>>(new Set());
  const [state, setState] = useState<"idle" | "comparing" | "applying">("idle");
  const [error, setError] = useState<string | null>(null);
  const [showIgnored, setShowIgnored] = useState(false);
  const scroller = useRef<HTMLDivElement>(null);
  const items = found?.items ?? [];
  const virtual = useVirtualizer({
    count: items.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW,
    overscan: 10,
  });

  useEffect(() => () => void api.cancelCompare(tab), [tab]);

  const changeMode = (next: SyncMode) => {
    setMode(next);
    setFound(null);
    setError(null);
    if (state === "comparing") void api.cancelCompare(tab);
  };

  const compare = async () => {
    setState("comparing");
    setError(null);
    setFound(null);
    try {
      const result = await api.compare(tab, mode, localDir, remoteDir);
      setFound(result);
      // Lo que podría perder datos se marca a mano.
      setChosen(
        new Set(result.items.flatMap((item, i) => (deletes(item) || item.reason === "targetNewer" ? [] : [i]))),
      );
    } catch (e) {
      if (asError(e).kind !== "cancelled") setError(errorText(e));
    } finally {
      setState("idle");
    }
  };

  const apply = async () => {
    setState("applying");
    try {
      await api.applySync(tab, [...chosen]);
      onClose();
    } catch (e) {
      setError(errorText(e));
      setState("idle");
    }
  };

  const toggle = (indexes: number[], on: boolean) =>
    setChosen((all) => {
      const next = new Set(all);
      for (const i of indexes) {
        if (on) next.add(i);
        else next.delete(i);
      }
      return next;
    });

  const totals = useMemo(() => {
    const picked = items.filter((_, i) => chosen.has(i));
    return {
      removed: picked.filter(deletes).length,
      size: picked.reduce((sum, item) => sum + (deletes(item) ? 0 : item.size), 0),
    };
  }, [items, chosen]);
  const extras = useMemo(() => items.flatMap((item, i) => (deletes(item) ? [i] : [])), [items]);

  return (
    <Modal title="Sincronizar carpetas" wide onClose={onClose}>
      <dl className="ends">
        <dt>Este equipo</dt>
        <dd>{localDir}</dd>
        <dt>Servidor</dt>
        <dd>{remoteDir}</dd>
      </dl>
      <fieldset className="modes">
        <legend>Qué hacer</legend>
        {(Object.keys(SYNC_MODES) as SyncMode[]).map((key) => (
          <label key={key} className="check">
            <input
              type="radio"
              name="modo"
              checked={mode === key}
              disabled={state === "applying" || (readOnly && key !== "download")}
              onChange={() => changeMode(key)}
            />
            <span>
              <strong>{SYNC_MODES[key].label}</strong> {SYNC_MODES[key].detail}
            </span>
          </label>
        ))}
      </fieldset>

      {found && (
        <>
          <p>
            {items.length === 0
              ? "Las dos carpetas ya están iguales."
              : `${count(items.length, "diferencia", "diferencias")}. ${count(found.same, "archivo ya está igual", "archivos ya están iguales")}.`}
            {found.ignored.length > 0 && (
              <>
                {" "}
                <button type="button" className="link" onClick={() => setShowIgnored(!showIgnored)}>
                  {showIgnored ? "Ocultar" : "Ver"} {count(found.ignored.length, "omitido", "omitidos")}
                </button>
              </>
            )}
          </p>
          {showIgnored && (
            <ul className="problems">
              {found.ignored.map((text, i) => (
                <li key={i}>{text}</li>
              ))}
            </ul>
          )}
          {extras.length > 0 && (
            <label className="check">
              <input
                type="checkbox"
                checked={extras.every((i) => chosen.has(i))}
                onChange={(e) => toggle(extras, e.target.checked)}
              />
              {mode === "upload"
                ? `Borrar del servidor lo que no está en este equipo (${extras.length}). No se puede deshacer.`
                : `Mandar a la papelera lo que no está en el servidor (${extras.length}).`}
            </label>
          )}
          {items.length > 0 && (
            <div ref={scroller} className="differences" role="group" aria-label="Diferencias">
              <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
                {virtual.getVirtualItems().map(({ index, start }) => {
                  const item = items[index]!;
                  const risky = deletes(item) || item.reason === "targetNewer";
                  return (
                    <label
                      key={index}
                      className={`difference${risky ? " risky" : ""}`}
                      style={{ transform: `translateY(${start}px)`, height: ROW }}
                    >
                      <input
                        type="checkbox"
                        checked={chosen.has(index)}
                        onChange={(e) => toggle([index], e.target.checked)}
                      />
                      <span title={item.path}>
                        {item.path}
                        {item.isDir && "/"}
                      </span>
                      <span>{ACTIONS[item.action]}</span>
                      <span>{REASONS[item.reason]}</span>
                      <span>{item.isDir ? "" : bytes(item.size)}</span>
                    </label>
                  );
                })}
              </div>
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
        {onSchedule && (
          <button type="button" className="quiet first" onClick={() => onSchedule(mode)}>
            Programar…
          </button>
        )}
        <button type="button" onClick={onClose}>
          {found && items.length === 0 ? "Cerrar" : "Cancelar"}
        </button>
        <button
          type="button"
          className={found ? undefined : "primary"}
          disabled={state !== "idle"}
          onClick={() => void compare()}
        >
          {state === "comparing" ? "Comparando…" : found ? "Comparar otra vez" : "Comparar"}
        </button>
        {items.length > 0 && (
          <button
            type="button"
            className={totals.removed > 0 ? "danger" : "primary"}
            disabled={chosen.size === 0 || state !== "idle"}
            onClick={() => void apply()}
          >
            {totals.removed > 0
              ? `Sincronizar y borrar ${totals.removed}`
              : `Sincronizar ${chosen.size} (${bytes(totals.size)})`}
          </button>
        )}
      </div>
    </Modal>
  );
}
