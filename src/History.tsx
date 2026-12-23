import { save } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useMemo, useState } from "react";
import { api, errorText, type HistoryRecord } from "./api";
import { bytes, count, duration, when } from "./format";

const PAGE = 200;

function summary(r: HistoryRecord): string {
  const up = r.direction === "upload";
  const parts = [
    count(r.copied, `archivo ${up ? "subido" : "bajado"}`, `archivos ${up ? "subidos" : "bajados"}`),
    bytes(r.bytes),
    duration(r.seconds),
  ];
  if (r.failed > 0) parts.push(count(r.failed, "fallido", "fallidos"));
  if (r.skipped > 0) parts.push(count(r.skipped, "omitido", "omitidos"));
  const state = { failed: "Detenida: ", cancelled: "Cancelada: " }[r.state as string] ?? "";
  return state + parts.join(", ");
}

/** Transferencias terminadas, también las de otros días. */
export function History() {
  const [records, setRecords] = useState<HistoryRecord[] | null>(null);
  const [filter, setFilter] = useState("");
  const [shown, setShown] = useState(PAGE);
  const [clearing, setClearing] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    void api.listHistory().then(setRecords, (e: unknown) => setMessage(errorText(e)));
    const stop = listen<HistoryRecord>("history", ({ payload }) =>
      setRecords((all) => [payload, ...(all ?? [])]),
    );
    return () => void stop.then((f) => f());
  }, []);

  const found = useMemo(() => {
    const wanted = filter.trim().toLowerCase();
    return (records ?? []).filter((r) =>
      [r.host, r.label, r.target, ...r.files].join("\n").toLowerCase().includes(wanted),
    );
  }, [records, filter]);

  const exportAll = async () => {
    try {
      const path = await save({
        title: "Exportar el historial",
        defaultPath: "historial-ftp.csv",
        filters: [{ name: "Hoja de cálculo", extensions: ["csv"] }],
      });
      if (!path) return;
      const total = await api.exportHistory(path);
      setMessage(`${count(total, "transferencia exportada", "transferencias exportadas")}.`);
    } catch (e) {
      setMessage(errorText(e));
    }
  };
  const clear = async () => {
    setClearing(false);
    try {
      await api.clearHistory();
      setRecords([]);
    } catch (e) {
      setMessage(errorText(e));
    }
  };

  if (records?.length === 0)
    return <p className="hint blank">Aquí quedan apuntadas las transferencias que terminan.</p>;
  return (
    <div className="history">
      <div className="history-tools">
        <input
          type="search"
          aria-label="Buscar en el historial"
          placeholder="Archivo, carpeta o servidor"
          value={filter}
          onChange={(e) => {
            setFilter(e.target.value);
            setShown(PAGE);
          }}
        />
        <span role="status">{message}</span>
        <button type="button" onClick={() => void exportAll()}>
          Exportar…
        </button>
        {clearing ? (
          <button type="button" className="danger" onClick={() => void clear()}>
            Borrar todo el historial
          </button>
        ) : (
          <button type="button" onClick={() => setClearing(true)}>
            Vaciar…
          </button>
        )}
      </div>
      {records !== null && found.length === 0 && <p className="hint">Nada coincide con la búsqueda.</p>}
      <table>
        <tbody>
          {found.slice(0, shown).map((r, i) => (
            <tr key={`${r.time}-${i}`} className={r.failed > 0 || r.state === "failed" ? "bad" : undefined}>
              <td>{when(r.time)}</td>
              <td title={r.files.join("\n")}>{r.label}</td>
              <td title={r.target}>
                {r.direction === "upload" ? "a" : "de"} {r.host}
              </td>
              <td title={r.problems.join("\n")}>{summary(r)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {found.length > shown && (
        <button type="button" className="link" onClick={() => setShown(shown + PAGE)}>
          Ver más
        </button>
      )}
    </div>
  );
}
