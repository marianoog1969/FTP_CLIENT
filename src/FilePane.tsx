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
import { MARK_SIGNS, MARKS, type Marks } from "./compare";
import { useFileTypes } from "./fileTypes";
import { matcher } from "./filter";
import { bytes, count, when } from "./format";
import { fileIcon, Icon } from "./Icon";
import { idea } from "./ideas";
import { Menu, type MenuItem } from "./Menu";
import { PathBar } from "./PathBar";
import { childPath, type Side } from "./paths";
import {
  COLUMN_WIDTH,
  DEFAULTS,
  ROW_HEIGHT,
  setColumn,
  usePrefs,
  type Column,
  type ColumnKey,
} from "./prefs";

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
  /** Solo en el servidor, y si se puede escribir en él. */
  onEdit?: (name: string) => void;
  onPermissions?: (names: string[]) => void;
  /** No se puede escribir en este lado: es un sitio de solo lectura. */
  locked: boolean;
  onSearch: () => void;
  onPreview: (name: string) => void;
  onProperties: (names: string[]) => void;
  onCopy: (names: string[]) => void;
  onPaste: () => void;
  /** Solo en este equipo. */
  onCompress?: (names: string[]) => void;
  onExtract?: (name: string) => void;
  /** Lo arrastrado se ha soltado fuera de la ventana. */
  onDropOutside?: (names: string[]) => void;
  /** Permisos de cada archivo, si no vienen en el listado. */
  readPermissions?: (names: string[]) => Promise<(string | null)[]>;
  /** Carpetas favoritas del sitio. Falta si la conexión no es de un sitio guardado. */
  favorites?: string[];
  onFavorites: (paths: string[]) => void;
  /** Diferencias con el otro panel, mientras se comparan. */
  marks: Marks | null;
  onlyDifferent: boolean;
  /** Aviso breve, como «Copiado». */
  message: string | null;
  /** Elemento que hay que dejar a la vista, cuando esté en la lista. */
  reveal: { name: string } | null;
  /** Envía al otro lado; `target` es la carpeta de destino si no es la que está abierta. */
  onSend: (names: string[], target?: string) => void;
  /** Órdenes del panel que van en su menú «Más». */
  more: MenuItem[];
  /** Cabecera del panel. */
  head: ReactNode;
  /** Va a la izquierda de la lista. */
  aside?: ReactNode;
}

const LABELS: Record<ColumnKey, string> = {
  size: "Tamaño",
  modified: "Modificado",
  type: "Tipo",
  permissions: "Permisos",
};
/** Lo menos que ocupa el nombre: si no cabe todo, la lista se desplaza a los lados. */
const NAME_WIDTH = 130;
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

const fallbackType = (name: string) => {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? `Archivo ${name.slice(dot + 1).toUpperCase()}` : "Archivo";
};

export function FilePane(props: Props) {
  const { side, path, entries, selected, active, canSend, onSelect, onSend, marks } = props;
  const { favorites, readPermissions, onlyDifferent } = props;
  const prefs = usePrefs();
  const rowHeight = ROW_HEIGHT[prefs.density];
  const columns = prefs.columns[side].filter((c) => c.visible);
  const shows = (key: ColumnKey) => columns.some((c) => c.key === key);
  const typeOf = useFileTypes(entries, prefs.nativeIcons || shows("type"));
  const [sort, setSort] = useState<{ key: SortKey; descending: boolean }>({
    key: "name",
    descending: false,
  });
  const [cursor, setCursor] = useState(0);
  const anchor = useRef(0);
  const [ghost, setGhost] = useState<{ x: number; y: number; names: string[] } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; groups: MenuItem[][] } | null>(null);
  const head = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  // `null` si no se está filtrando.
  const [filter, setFilter] = useState<string | null>(null);
  const filterInput = useRef<HTMLInputElement>(null);

  const all = useMemo(() => sorted(entries, sort.key, sort.descending), [entries, sort]);
  const rows = useMemo(() => {
    const matches = filter?.trim() ? matcher(filter) : null;
    const different = onlyDifferent ? marks : null;
    if (!matches && !different) return all;
    return all.filter((e) => (!matches || matches(e.name)) && (!different || different.has(e.name)));
  }, [all, filter, marks, onlyDifferent]);
  const chosen = useMemo(() => new Set(selected), [selected]);
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => rowHeight,
    overscan: 12,
  });
  useEffect(() => virtual.measure(), [virtual, rowHeight]);
  const items = virtual.getVirtualItems();

  // Los permisos de Windows se leen archivo por archivo: solo se piden los de las filas a la vista.
  const [rights, setRights] = useState<ReadonlyMap<string, string | null>>(new Map());
  const asked = useRef(new Set<string>());
  useEffect(() => {
    asked.current = new Set();
    setRights(new Map());
  }, [entries]);
  const wantsRights = readPermissions !== undefined && shows("permissions");
  useEffect(() => {
    if (!wantsRights) return;
    const round = asked.current;
    const names = items.flatMap(({ index }) => rows[index]?.name ?? []).filter((n) => !round.has(n));
    if (names.length === 0) return;
    names.forEach((n) => round.add(n));
    void readPermissions(names)
      .then((found) => {
        if (round !== asked.current) return;
        setRights((all) => new Map([...all, ...names.map((n, i) => [n, found[i] ?? null] as const)]));
      })
      .catch(() => {});
  });

  useEffect(() => {
    setCursor(0);
    anchor.current = 0;
    scroller.current?.scrollTo({ top: 0 });
    setFilter(null);
  }, [path]);

  // Lo que el filtro esconde deja de estar seleccionado: no se borra ni se copia nada sin verlo.
  useEffect(() => {
    const visible = new Set(rows.map((e) => e.name));
    if (selected.some((name) => !visible.has(name))) onSelect(selected.filter((n) => visible.has(n)));
  }, [rows, selected, onSelect]);

  const { reveal } = props;
  const revealed = useRef(reveal);
  useEffect(() => {
    if (!reveal || revealed.current === reveal) return;
    const index = rows.findIndex((e) => e.name === reveal.name);
    if (index < 0) return;
    revealed.current = reveal;
    setCursor(index);
    anchor.current = index;
    onSelect([reveal.name]);
    virtual.scrollToIndex(index);
    scroller.current?.focus();
  }, [reveal, rows, onSelect, virtual]);

  const toggleFilter = () => {
    if (filter === null) setFilter("");
    else closeFilter();
  };
  const closeFilter = () => {
    setFilter(null);
    scroller.current?.focus();
  };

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
    const page = Math.max(1, Math.floor((scroller.current?.clientHeight ?? rowHeight) / rowHeight) - 1);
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
    } else if (event.key === "Enter" && event.altKey) {
      if (selected.length > 0) props.onProperties(selected);
    } else if (event.key === "Enter" && rows[cursor]) activate(rows[cursor]);
    else if (event.key === "Backspace") props.onUp();
    else if (event.key === "F5") props.onRefresh();
    else if (event.key === "F2" && selected.length === 1 && !props.locked) props.onRename(selected[0]!);
    else if (event.key === "Delete" && selected.length > 0 && !props.locked) props.onDelete(selected);
    else if (event.key === "a" && event.ctrlKey) onSelect(rows.map((e) => e.name));
    else if (event.key === "c" && event.ctrlKey && selected.length > 0) props.onCopy(selected);
    else if (event.key === "v" && event.ctrlKey) props.onPaste();
    else if (event.key === " " && rows[cursor]?.kind === "file") props.onPreview(rows[cursor].name);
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
      if (!dragging || !e) return;
      const outside =
        e.clientX < 0 || e.clientY < 0 || e.clientX >= innerWidth || e.clientY >= innerHeight;
      if (outside) return props.onDropOutside?.(names);
      const drop = target(e);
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

  // Se tira del borde izquierdo de la columna, porque a ese lado está el nombre, que se ajusta solo.
  const resize = (event: PointerEvent, { key, width }: Column) => {
    event.preventDefault();
    const from = event.clientX;
    const move = (e: globalThis.PointerEvent) => {
      const next = Math.round(width + from - e.clientX);
      setColumn(side, key, { width: Math.min(COLUMN_WIDTH.max, Math.max(COLUMN_WIDTH.min, next)) });
    };
    const end = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  };

  const columnGroups = (): MenuItem[][] => [
    prefs.columns[side].map((c) => ({
      label: LABELS[c.key],
      checked: c.visible,
      run: () => setColumn(side, c.key, { visible: !c.visible }),
    })),
    [
      {
        label: "Volver a las de siempre",
        run: () => DEFAULTS.columns[side].forEach((c) => setColumn(side, c.key, c)),
      },
    ],
  ];

  const favoriteGroups = (saved: string[]): MenuItem[][] => {
    const here = saved.includes(path);
    const toggle: MenuItem = {
      label: here ? "Quitar esta carpeta de favoritas" : "Añadir esta carpeta a favoritas",
      run: () => props.onFavorites(here ? saved.filter((p) => p !== path) : [...saved, path]),
    };
    return [...(saved.length > 0 ? [saved.map((p) => ({ label: p, run: () => props.onGo(p) }))] : []), [toggle]];
  };

  const moreGroups = (): MenuItem[][] => [
    [
      { label: "Nueva carpeta…", disabled: props.locked, run: props.onNewFolder },
      { label: "Actualizar", keys: "F5", run: props.onRefresh },
      ...props.more,
    ],
    ...(favorites ? favoriteGroups(favorites) : []),
  ];

  const openBelow = (event: MouseEvent, groups: MenuItem[][]) => {
    const box = event.currentTarget.getBoundingClientRect();
    setMenu({ x: box.left, y: box.bottom + 4, groups });
  };

  const header = (key: SortKey, label: string) => (
    <button
      type="button"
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
    setMenu({ x: event.clientX, y: event.clientY, groups: menuGroups(names) });
  };

  const menuGroups = (names: string[]): MenuItem[][] => {
    const only = names.length === 1 ? entries.find((e) => e.name === names[0]) : undefined;
    const general: MenuItem[] = [
      { label: "Pegar", keys: "Ctrl+V", run: props.onPaste },
      { label: "Nueva carpeta…", disabled: props.locked, run: props.onNewFolder },
      { label: "Buscar en esta carpeta…", keys: "Ctrl+Mayús+F", run: props.onSearch },
      { label: "Actualizar", keys: "F5", run: props.onRefresh },
    ];
    if (names.length === 0) return [general];
    const { onEdit, onPermissions, onCompress, onExtract } = props;
    const transfer: MenuItem[] = [{ label: verb, disabled: !canSend, run: () => onSend(names) }];
    if (only && only.kind !== "file")
      transfer.unshift({ label: "Abrir", run: () => props.onOpen(only.name) });
    if (onEdit && only && only.kind !== "dir")
      transfer.push({ label: "Editar", run: () => onEdit(only.name) });
    if (only?.kind === "file") {
      const run = () => props.onPreview(only.name);
      transfer.push({ label: "Vista previa", keys: "Espacio", run });
    }
    transfer.push({ label: "Copiar", keys: "Ctrl+C", run: () => props.onCopy(names) });
    if (onCompress) transfer.push({ label: "Comprimir en ZIP…", run: () => onCompress(names) });
    if (onExtract && only?.kind === "file" && /\.zip$/i.test(only.name))
      transfer.push({ label: "Descomprimir", run: () => onExtract(only.name) });
    const change: MenuItem[] = [
      {
        label: "Cambiar nombre…",
        keys: "F2",
        disabled: !only || props.locked,
        run: () => props.onRename(names[0]!),
      },
    ];
    if (onPermissions) change.push({ label: "Permisos…", run: () => onPermissions(names) });
    change.push(
      {
        label: "Borrar…",
        keys: "Supr",
        danger: true,
        disabled: props.locked,
        run: () => props.onDelete(names),
      },
      { label: "Propiedades", keys: "Alt+Intro", run: () => props.onProperties(names) },
    );
    return [transfer, change, general];
  };

  const selectedSize = rows.reduce((sum, e) => sum + (chosen.has(e.name) && e.kind === "file" ? e.size : 0), 0);
  const verb = side === "local" ? "Subir" : "Bajar";
  const emptyText =
    all.length === 0
      ? "Esta carpeta está vacía."
      : filter?.trim()
        ? "Ningún nombre coincide con el filtro."
        : "Aquí no hay diferencias con el otro panel.";

  const cell = (entry: Entry, key: ColumnKey): string => {
    const folder = entry.kind !== "file";
    switch (key) {
      case "size":
        return folder ? "" : bytes(entry.size);
      case "modified":
        return when(entry.modified);
      case "type":
        return typeOf(entry)?.label ?? (folder ? "Carpeta" : fallbackType(entry.name));
      case "permissions":
        return entry.permissions ?? rights.get(entry.name) ?? "";
    }
  };
  const grid = {
    gridTemplateColumns: [`minmax(${NAME_WIDTH}px, 1fr)`, ...columns.map((c) => `${c.width}px`)].join(" "),
  };
  const minWidth = columns.reduce((sum, c) => sum + c.width, NAME_WIDTH + 40);

  return (
    <section
      className={`pane ${side}${props.dropping ? " drop-target" : ""}`}
      data-pane={side}
      aria-label={props.title}
      onKeyDown={(e) => {
        if (e.key.toLowerCase() !== "f" || !e.ctrlKey || !active) return;
        e.preventDefault();
        if (e.shiftKey) return props.onSearch();
        setFilter((f) => f ?? "");
        filterInput.current?.select();
      }}
    >
      <div className="pane-head">{props.head}</div>
      <div className="path">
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
        <PathBar path={path} disabled={!active} onGo={props.onGo} />
        {favorites && !idea(42) && (
          <button
            type="button"
            className="tool"
            title="Carpetas favoritas de este sitio"
            aria-label="Carpetas favoritas"
            aria-haspopup="menu"
            aria-pressed={favorites.includes(path)}
            onClick={(e) => openBelow(e, favoriteGroups(favorites))}
          >
            <Icon name="star" />
          </button>
        )}
        <button
          type="button"
          className="tool"
          title="Buscar en esta carpeta y en sus subcarpetas (Ctrl+Mayús+F)"
          aria-label="Buscar en subcarpetas"
          disabled={!active}
          onClick={props.onSearch}
        >
          <Icon name="find" />
          {idea(41) && "Buscar"}
        </button>
        <button
          type="button"
          className="tool"
          title="Filtrar por nombre (Ctrl+F)"
          aria-label="Filtrar por nombre"
          aria-pressed={filter !== null}
          disabled={!active}
          onClick={toggleFilter}
        >
          <Icon name="search" />
          {idea(41) && "Filtrar"}
        </button>
        {!idea(42) && (
          <>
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
          disabled={!active || props.locked}
          onClick={props.onNewFolder}
        >
          <Icon name="newFolder" />
        </button>
          </>
        )}
        {idea(42) && (
          <button
            type="button"
            className="more"
            aria-haspopup="menu"
            disabled={!active}
            onClick={(e) => openBelow(e, moreGroups())}
          >
            <Icon name="more" />
            Más
          </button>
        )}
      </div>

      {filter !== null && (
        <div className="filter">
          <input
            ref={filterInput}
            autoFocus
            type="text"
            spellCheck={false}
            aria-label="Filtrar por nombre"
            placeholder="Parte del nombre, o *.jpg"
            value={filter}
            onChange={(e) => {
              setFilter(e.target.value);
              setCursor(0);
              anchor.current = 0;
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") closeFilter();
              else if (e.key === "ArrowDown" || e.key === "Enter") scroller.current?.focus();
              else return;
              e.preventDefault();
            }}
          />
          <button type="button" onClick={closeFilter}>
            Quitar el filtro
          </button>
        </div>
      )}

      <div className="pane-body">
        {props.aside}
        <div className="list">
          <div
            className="columns"
            onContextMenu={(e) => {
              e.preventDefault();
              setMenu({ x: e.clientX, y: e.clientY, groups: columnGroups() });
            }}
          >
            <div ref={head} className="columns-view">
              <div className="cells" style={{ ...grid, minWidth }}>
                {header("name", "Nombre")}
                {columns.map((c) => (
                  <div key={c.key} className={`column col-${c.key}`}>
                    <span className="grip" title="Cambiar el ancho" onPointerDown={(e) => resize(e, c)} />
                    {c.key === "size" || c.key === "modified" ? (
                      header(c.key, LABELS[c.key])
                    ) : (
                      <span>{LABELS[c.key]}</span>
                    )}
                  </div>
                ))}
              </div>
            </div>
            <button
              type="button"
              className="tool"
              title="Elegir columnas"
              aria-label="Elegir columnas"
              aria-haspopup="menu"
              onClick={(e) => openBelow(e, columnGroups())}
            >
              <Icon name="columns" />
            </button>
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
            onScroll={(e) => {
              if (head.current) head.current.scrollLeft = e.currentTarget.scrollLeft;
            }}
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
            {active && !props.error && !props.loading && rows.length === 0 && (
              <div className="empty">
                <p>{emptyText}</p>
              </div>
            )}
            {!props.error && (
              <div style={{ height: virtual.getTotalSize(), minWidth, position: "relative" }}>
                {items.map(({ index, start }) => {
                  const entry = rows[index];
                  if (!entry) return null;
                  const native = prefs.nativeIcons ? typeOf(entry)?.icon : null;
                  const mark = marks?.get(entry.name);
                  const look = [
                    "row cells",
                    index === cursor && "cursor",
                    entry.hidden && "dim",
                    mark && `mark-${mark}`,
                  ];
                  return (
                    <div
                      key={entry.name}
                      id={`${side}-${index}`}
                      role="option"
                      aria-selected={chosen.has(entry.name)}
                      className={look.filter(Boolean).join(" ")}
                      data-path={entry.kind === "dir" ? childPath(path, entry.name) : undefined}
                      style={{ transform: `translateY(${start}px)`, height: rowHeight, ...grid }}
                      onPointerDown={(e) => startDrag(e, entry.name)}
                      onClick={(e) => click(e, index)}
                      onDoubleClick={() => activate(entry)}
                      onContextMenu={(e) => openMenu(e, index)}
                    >
                      <span className="col-name" title={entry.name}>
                        {native ? (
                          <img className="icon" src={native} alt="" draggable={false} />
                        ) : (
                          <Icon name={entry.kind === "file" ? fileIcon(entry.name) : "folder"} />
                        )}
                        <span>{entry.name}</span>
                        {entry.isLink && <em>enlace</em>}
                        {mark &&
                          (idea(34) ? (
                            <em className="sign" title={MARKS[mark]} aria-label={MARKS[mark]}>
                              {MARK_SIGNS[mark]}
                            </em>
                          ) : (
                            <em className="mark">{MARKS[mark]}</em>
                          ))}
                      </span>
                      {columns.map((c) => {
                        const text = cell(entry, c.key);
                        return (
                          <span key={c.key} className={`col-${c.key}`} title={text || undefined}>
                            {text}
                          </span>
                        );
                      })}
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
          props.message ??
          (props.loading
            ? "Cargando…"
            : active &&
              (selected.length > 0
                ? `${count(selected.length, "seleccionado", "seleccionados")}, ${bytes(selectedSize)}`
                : rows.length < all.length
                  ? `${rows.length} de ${count(all.length, "elemento", "elementos")}`
                  : count(rows.length, "elemento", "elementos")))}
      </footer>

      {menu && <Menu x={menu.x} y={menu.y} groups={menu.groups} onClose={closeMenu} />}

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
