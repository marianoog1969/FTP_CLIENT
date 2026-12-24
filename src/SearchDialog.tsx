import { useVirtualizer } from "@tanstack/react-virtual";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { api, asError, errorText, newTask, type Found, type Hit, type SearchEnd } from "./api";
import { Modal } from "./Dialogs";
import { bytes, count, when } from "./format";
import { FileIcon, Icon } from "./Icon";
import type { Side } from "./paths";

const ROW = 28;

interface Props {
  tab: number;
  side: Side;
  dir: string;
  canSend: boolean;
  /** Abre la carpeta y deja marcado lo encontrado. */
  onShow: (dir: string, name: string) => void;
  onSend: (dir: string, name: string) => void;
  onClose: () => void;
}

/** Carpeta de un resultado, contada desde aquella en la que se busca. */
const relative = (dir: string, base: string) => dir.slice(base.length).replace(/^[\\/]+/, "");

export function SearchDialog({ tab, side, dir, canSend, onShow, onSend, onClose }: Props) {
  const [text, setText] = useState("");
  const [hits, setHits] = useState<Hit[]>([]);
  const [task, setTask] = useState<number | null>(null);
  const [current, setCurrent] = useState("");
  const [end, setEnd] = useState<SearchEnd | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [chosen, setChosen] = useState<number | null>(null);
  const running = useRef<number | null>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({
    count: hits.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW,
    overscan: 10,
  });

  const stop = () => {
    if (running.current !== null) void api.cancelTask(running.current);
  };
  useEffect(() => {
    const heard = listen<Found>("found", ({ payload }) => {
      if (payload.task !== running.current) return;
      setCurrent(payload.current);
      if (payload.hits.length > 0) setHits((all) => [...all, ...payload.hits]);
    });
    return () => {
      stop();
      running.current = null;
      void heard.then((f) => f());
    };
  }, []);

  const search = async (event: FormEvent) => {
    event.preventDefault();
    stop();
    const id = newTask();
    running.current = id;
    setTask(id);
    setHits([]);
    setChosen(null);
    setEnd(null);
    setError(null);
    setCurrent(dir);
    try {
      const result = await api.search(id, tab, side, dir, text.trim());
      if (running.current === id) setEnd(result);
    } catch (e) {
      if (running.current === id && asError(e).kind !== "cancelled") setError(errorText(e));
    } finally {
      if (running.current === id) {
        running.current = null;
        setTask(null);
      }
    }
  };

  const hit = chosen === null ? undefined : hits[chosen];
  const found = count(hits.length, "resultado", "resultados");
  return (
    <Modal title={side === "local" ? "Buscar en este equipo" : "Buscar en el servidor"} wide onClose={onClose}>
      <form className="search-line" onSubmit={(e) => void search(e)}>
        <input
          autoFocus
          required
          spellCheck={false}
          aria-label="Nombre que se busca"
          placeholder="Parte del nombre, o *.jpg"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        {task === null ? (
          <button type="submit" className="primary">
            Buscar
          </button>
        ) : (
          <button type="button" onClick={stop}>
            Parar
          </button>
        )}
      </form>
      <p className="search-state" role="status" title={task === null ? undefined : current}>
        {task !== null
          ? `${found}. Buscando en ${current}`
          : end
            ? end.full
              ? `Hay demasiados resultados: se ven los ${hits.length.toLocaleString("es-ES")} primeros.`
              : `${found} en ${count(end.visited, "carpeta", "carpetas")}.`
            : hits.length > 0
              ? `${found}. La búsqueda no ha terminado.`
              : `En ${dir} y sus subcarpetas.`}
      </p>
      <div
        ref={scroller}
        className="differences hits"
        role="listbox"
        aria-label="Resultados"
        tabIndex={0}
        onKeyDown={(e) => {
          const move = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
          if (move !== 0 && hits.length > 0) {
            const next = Math.min(hits.length - 1, Math.max(0, (chosen ?? -1) + move));
            setChosen(next);
            virtual.scrollToIndex(next);
          } else if (e.key === "Enter" && hit) onShow(hit.dir, hit.entry.name);
          else return;
          e.preventDefault();
        }}
      >
        <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
          {virtual.getVirtualItems().map(({ index, start }) => {
            const { dir: folder, entry } = hits[index]!;
            return (
              <div
                key={index}
                role="option"
                aria-selected={index === chosen}
                className="hit"
                style={{ transform: `translateY(${start}px)`, height: ROW }}
                onClick={() => setChosen(index)}
                onDoubleClick={() => onShow(folder, entry.name)}
              >
                {entry.kind === "file" ? <FileIcon name={entry.name} /> : <Icon name="folder" />}
                <span title={entry.name}>{entry.name}</span>
                <span title={folder}>{relative(folder, dir)}</span>
                <span>{entry.kind === "file" ? bytes(entry.size) : ""}</span>
                <span>{when(entry.modified)}</span>
              </div>
            );
          })}
        </div>
      </div>
      {end && end.problems.length > 0 && (
        <p className="notice warn" title={end.problems.join("\n")}>
          {count(end.problems.length, "carpeta no se ha podido leer", "carpetas no se han podido leer")}.
        </p>
      )}
      {error && (
        <p className="notice error" role="alert">
          {error}
        </p>
      )}
      <div className="actions">
        <button type="button" onClick={onClose}>
          Cerrar
        </button>
        <button
          type="button"
          disabled={!hit || !canSend}
          onClick={() => hit && onSend(hit.dir, hit.entry.name)}
        >
          {side === "local" ? "Subir" : "Bajar"}
        </button>
        <button type="button" disabled={!hit} onClick={() => hit && onShow(hit.dir, hit.entry.name)}>
          Ver en su carpeta
        </button>
      </div>
    </Modal>
  );
}
