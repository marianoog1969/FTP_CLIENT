import { useVirtualizer } from "@tanstack/react-virtual";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
} from "react";
import type { Entry } from "./api";
import { bytes, count, when } from "./format";
import { Icon } from "./Icon";
import { Menu, type MenuItem } from "./Menu";
import { childPath, type Side } from "./paths";

type SortKey = "name" | "size" | "modified";

interface Props {
  side: Side;
  title: string;
  path: string;
  entries: Entry[];
  loading: boolean;
  /** Operación en marcha sobre esta carpeta, como «Borrando…». */
  busy: string | null;
  error: string | null;
  active: boolean;
  canSend: boolean;
  dropping: boolean;
  drives: string[];
  selected: string[];
  onSelect: (names: string[]) => void;
  onGo: (path: string) => void;
  onOpen: (name: string) => void;
  onUp: () => void;
  onRefresh: () => void;
  onNewFolder: () => void;
  onRename: (name: string) => void;
  onDelete: (names: string[]) => void;
  /** Solo en el servidor. */
  onEdit?: (name: string) => void;
  onPermissions?: (names: string[]) => void;
  /** Envía al otro lado; `target` es la carpeta de destino si no es la que está abierta. */
  onSend: (names: string[], target?: string) => void;
  /** Botones propios de este panel. */
  tools?: ReactNode;
  /** Va a la izquierda de la lista. */
  aside?: ReactNode;
}

const ROW = 28;
const collator = new Intl.Collator("es", { numeric: true, sensitivity: "base" });

function sorted(entries: Entry[], key: SortKey, descending: boolean): Entry[] {
  const direction = descending ? -1 : 1;
  return [...entries].sort((a, b) => {
    // Las carpetas van siempre delante.
    const folders = Number(b.kind === "dir") - Number(a.kind === "dir");
    if (folders !== 0) return folders;
    const byKey = key === "name" ? 0 : (a[key] ?? 0) - (b[key] ?? 0);
    return direction * (byKey || collator.compare(a.name, b.name));
  });
}

export function FilePane(props: Props) {
  const { side, path, entries, selected, active, canSend, onSelect, onSend } = props;
  const [sort, setSort] = useState<{ key: SortKey; descending: boolean }>({
    key: "name",
    descending: false,
  });
  const [typedPath, setTypedPath] = useState(path);
  const [cursor, setCursor] = useState(0);
  const anchor = useRef(0);
  const [ghost, setGhost] = useState<{ x: number; y: number; names: string[] } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; names: string[] } | null>(null);
  const scroller = useRef<HTMLDivElement>(null);

  const rows = useMemo(() => sorted(entries, sort.key, sort.descending), [entries, sort]);
  const chosen = useMemo(() => new Set(selected), [selected]);
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW,
    overscan: 12,
  });

  useEffect(() => {
    setTypedPath(path);
    setCursor(0);
    anchor.current = 0;
    scroller.current?.scrollTo({ top: 0 });
  }, [path]);

  const range = (from: number, to: number) =>
    rows.slice(Math.min(from, to), Math.max(from, to) + 1).map((e) => e.name);

  const click = (event: MouseEvent, index: number) => {
    const { name } = rows[index]!;
    setCursor(index);
    if (event.shiftKey) return onSelect(range(anchor.current, index));
    anchor.current = index;
    if (event.ctrlKey) {
      onSelect(chosen.has(name) ? selected.filter((n) => n !== name) : [...selected, name]);
    } else onSelect([name]);
  };

  const activate = (entry: Entry) => {
    if (entry.kind !== "file") props.onOpen(entry.name);
    else if (canSend) onSend([entry.name]);
  };

  const keyDown = (event: KeyboardEvent) => {
    const page = Math.max(1, Math.floor((scroller.current?.clientHeight ?? ROW) / ROW) - 1);
    const moves: Record<string, number> = {
      ArrowDown: cursor + 1,
      ArrowUp: cursor - 1,
      PageDown: cursor + page,
      PageUp: cursor - page,
      Home: 0,
      End: rows.length - 1,
    };
    const move = moves[event.key];
    if (move !== undefined && rows.length > 0) {
      const next = Math.min(rows.length - 1, Math.max(0, move));
      setCursor(next);
      virtual.scrollToIndex(next);
      if (event.shiftKey) onSelect(range(anchor.current, next));
      else {
        anchor.current = next;
        onSelect([rows[next]!.name]);
      }
    } else if (event.key === "Enter" && rows[cursor]) activate(rows[cursor]);
    else if (event.key === "Backspace") props.onUp();
    else if (event.key === "F5") props.onRefresh();
    else if (event.key === "F2" && selected.length === 1) props.onRename(selected[0]!);
    else if (event.key === "Delete" && selected.length > 0) props.onDelete(selected);
    else if (event.key === "a" && event.ctrlKey) onSelect(rows.map((e) => e.name));
    else return;
    event.preventDefault();
  };

  // Arrastre propio entre paneles: el nativo del navegador anularía el del Explorador de Windows.
  const startDrag = (event: PointerEvent, name: string) => {
    if (event.button !== 0 || !canSend) return;
    const start = { x: event.clientX, y: event.clientY };
    const names = chosen.has(name) ? selected : [name];
    let dragging = false;
    let marked: Element | null = null;

    const mark = (element: Element | null) => {
      if (element === marked) return;
      marked?.classList.remove("drop-target");
      element?.classList.add("drop-target");
      marked = element;
    };
    const target = (e: globalThis.PointerEvent) => {
      const under = document.elementFromPoint(e.clientX, e.clientY);
      const pane = under?.closest<HTMLElement>("[data-pane]");
      if (!pane || pane.dataset.pane === side) return null;
      return under?.closest<HTMLElement>("[data-path]") ?? pane;
    };
    const move = (e: globalThis.PointerEvent) => {
      if (!dragging && Math.hypot(e.clientX - start.x, e.clientY - start.y) < 6) return;
      dragging = true;
      setGhost({ x: e.clientX, y: e.clientY, names });
      mark(target(e));
    };
    const finish = (e?: globalThis.PointerEvent) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", escape);
      mark(null);
      setGhost(null);
      const drop = dragging && e ? target(e) : null;
      if (drop) onSend(names, drop.dataset.path);
    };
    const cancel = () => finish();
    const escape = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") finish();
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", escape);
  };

  const closeMenu = useCallback(() => setMenu(null), []);

  const header = (key: SortKey, label: string) => (
    <button
      type="button"
      className={`col-${key}`}
      aria-pressed={sort.key === key}
      onClick={() => setSort({ key, descending: sort.key === key && !sort.descending })}
    >
      {label}
      {sort.key === key && <span aria-hidden="true">{sort.descending ? " ↓" : " ↑"}</span>}
    </button>
  );

  const openMenu = (event: MouseEvent, index: number | null) => {
    event.preventDefault();
    event.stopPropagation();
    if (!active) return;
    let names: string[] = [];
    if (index !== null) {
      const { name } = rows[index]!;
      names = chosen.has(name) ? selected : [name];
      setCursor(index);
      anchor.current = index;
    }
    onSelect(names);
    setMenu({ x: event.clientX, y: event.clientY, names });
  };

  const menuGroups = (names: string[]): MenuItem[][] => {
    const only = names.length === 1 ? entries.find((e) => e.name === names[0]) : undefined;
    const general: MenuItem[] = [
      { label: "Nueva carpeta…", run: props.onNewFolder },
      { label: "Actualizar", keys: "F5", run: props.onRefresh },
    ];
    if (names.length === 0) return [general];
    const { onEdit, onPermissions } = props;
    const transfer: MenuItem[] = [{ label: verb, disabled: !canSend, run: () => onSend(names) }];
    if (only && only.kind !== "file")
      transfer.unshift({ label: "Abrir", run: () => props.onOpen(only.name) });
    if (onEdit && only && only.kind !== "dir")
      transfer.push({ label: "Editar", run: () => onEdit(only.name) });
    const change: MenuItem[] = [
      {
        label: "Cambiar nombre…",
        keys: "F2",
        disabled: !only,
        run: () => props.onRename(names[0]!),
      },
    ];
    if (onPermissions) change.push({ label: "Permisos…", run: () => onPermissions(names) });
    change.push({ label: "Borrar…", keys: "Supr", danger: true, run: () => props.onDelete(names) });
    return [transfer, change, general];
  };

  const selectedSize = rows.reduce((sum, e) => sum + (chosen.has(e.name) ? e.size : 0), 0);
  const verb = side === "local" ? "Subir" : "Bajar";

  return (
    <section
      className={`pane ${side}${props.dropping ? " drop-target" : ""}`}
      data-pane={side}
      aria-label={props.title}
    >
      <div className="pane-head">
        <h2>{props.title}</h2>
        {props.tools}
        <button
          type="button"
          className="send"
          disabled={!canSend || selected.length === 0}
          onClick={() => onSend(selected)}
        >
          {verb}
        </button>
      </div>
      <div className="path">
        {props.drives.length > 1 && (
          <select
            aria-label="Unidad"
            value={props.drives.find((d) => path.toUpperCase().startsWith(d.toUpperCase())) ?? ""}
            onChange={(e) => props.onGo(e.target.value)}
          >
            <option value="" hidden />
            {props.drives.map((d) => (
              <option key={d}>{d}</option>
            ))}
          </select>
        )}
        <form
          onSubmit={(e) => {
            e.preventDefault();
            props.onGo(typedPath.trim());
          }}
        >
          <input
            aria-label="Carpeta"
            spellCheck={false}
            disabled={!active}
            value={typedPath}
            onChange={(e) => setTypedPath(e.target.value)}
            onBlur={() => setTypedPath(path)}
          />
        </form>
        <button
          type="button"
          className="tool"
          title="Subir un nivel"
          aria-label="Subir un nivel"
          disabled={!active}
          onClick={props.onUp}
        >
          <Icon name="up" />
        </button>
        <button
          type="button"
          className="tool"
          title="Actualizar (F5)"
          aria-label="Actualizar"
          disabled={!active}
          onClick={props.onRefresh}
        >
          <Icon name="refresh" />
        </button>
        <button
          type="button"
          className="tool"
          title="Nueva carpeta"
          aria-label="Nueva carpeta"
          disabled={!active}
          onClick={props.onNewFolder}
        >
          <Icon name="newFolder" />
        </button>
      </div>

      <div className="pane-body">
        {props.aside}
        <div className="list">
          <div className="columns">
            {header("name", "Nombre")}
            {header("size", "Tamaño")}
            {header("modified", "Modificado")}
            {side === "remote" && <span className="col-permissions">Permisos</span>}
          </div>

          <div
            ref={scroller}
            className="rows"
            role="listbox"
            aria-multiselectable="true"
            aria-label={`Archivos de ${props.title}`}
            aria-busy={props.loading || props.busy !== null}
            aria-activedescendant={rows[cursor] ? `${side}-${cursor}` : undefined}
            tabIndex={0}
            onKeyDown={keyDown}
            onClick={(e) => e.target === e.currentTarget && onSelect([])}
            onContextMenu={(e) => openMenu(e, null)}
          >
            {props.error && (
              <div className="empty" role="alert">
                <p>{props.error}</p>
                <button type="button" onClick={props.onRefresh}>
                  Reintentar
                </button>
              </div>
            )}
            {!active && (
              <div className="empty">
                <p>Conecta con un servidor para ver aquí sus archivos.</p>
              </div>
            )}
            {active && !props.error && !props.loading && rows.length === 0 && (
              <div className="empty">
                <p>Esta carpeta está vacía.</p>
              </div>
            )}
            {!props.error && (
              <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
                {virtual.getVirtualItems().map(({ index, start }) => {
                  const entry = rows[index]!;
                  const folder = entry.kind !== "file";
                  return (
                    <div
                      key={entry.name}
                      id={`${side}-${index}`}
                      role="option"
                      aria-selected={chosen.has(entry.name)}
                      className={`row${index === cursor ? " cursor" : ""}${entry.hidden ? " dim" : ""}`}
                      data-path={entry.kind === "dir" ? childPath(path, entry.name) : undefined}
                      style={{ transform: `translateY(${start}px)`, height: ROW }}
                      onPointerDown={(e) => startDrag(e, entry.name)}
                      onClick={(e) => click(e, index)}
                      onDoubleClick={() => activate(entry)}
                      onContextMenu={(e) => openMenu(e, index)}
                    >
                      <span className="col-name" title={entry.name}>
                        <Icon name={folder ? "folder" : "file"} />
                        <span>{entry.name}</span>
                        {entry.isLink && <em>enlace</em>}
                      </span>
                      <span className="col-size">{folder ? "" : bytes(entry.size)}</span>
                      <span className="col-modified">{when(entry.modified)}</span>
                      {side === "remote" && (
                        <span className="col-permissions">{entry.permissions}</span>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      </div>

      <footer>
        {props.busy ??
          (props.loading
            ? "Cargando…"
            : active &&
              (selected.length > 0
                ? `${count(selected.length, "seleccionado", "seleccionados")}, ${bytes(selectedSize)}`
                : count(rows.length, "elemento", "elementos")))}
      </footer>

      {menu && <Menu x={menu.x} y={menu.y} groups={menuGroups(menu.names)} onClose={closeMenu} />}

      {ghost && (
        <div className={`ghost ${side}`} style={{ left: ghost.x + 14, top: ghost.y + 10 }}>
          {verb}{" "}
          {ghost.names.length === 1
            ? ghost.names[0]
            : count(ghost.names.length, "elemento", "elementos")}
        </div>
      )}
    </section>
  );
}
