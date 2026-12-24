import { useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { api, type Entry, type Folder } from "./api";
import { Icon } from "./Icon";
import { childPath, isInside, plainPath, type Side } from "./paths";

interface Props {
  side: Side;
  tab: number;
  /** Carpeta abierta en el panel. */
  path: string;
  /** Contenido de esa carpeta: cuando cambia, su rama se vuelve a leer. */
  entries: Entry[];
  onGo: (path: string) => void;
  /** Carpeta del sitio, en la que empieza el árbol mientras no se salga de ella. */
  base?: string;
}

interface Node {
  /** Una carpeta puede aparecer dos veces: en «Documentos» y dentro de su unidad. */
  key: string;
  root: number;
  depth: number;
  folder: Folder;
}

const collator = new Intl.Collator("es", { numeric: true, sensitivity: "base" });
const ROOT: Folder[] = [{ name: "/", path: "/", expandable: true, kind: "server" }];

/** Subcarpetas de un listado del servidor. No se sabe si tienen otras dentro hasta abrirlas. */
const foldersOf = (path: string, entries: Entry[]): Folder[] =>
  entries
    .filter((e) => e.kind === "dir")
    .map((e) => ({ name: e.name, path: childPath(path, e.name), expandable: true, kind: "folder" }));

/** Deja a la vista una rama, también si está muy adentro y no cabe a lo ancho. */
function reveal(key: string) {
  const branch = document.getElementById(key);
  const tree = branch?.parentElement;
  if (!branch || !tree) return;
  branch.scrollIntoView({ block: "nearest" });
  const [twist, label] = [branch.firstElementChild!, branch.lastElementChild!];
  const left = tree.getBoundingClientRect().left;
  const start = twist.getBoundingClientRect().left - left + tree.scrollLeft;
  const end = label.getBoundingClientRect().right - left + tree.scrollLeft;
  tree.scrollLeft = Math.min(start, Math.max(0, end + 8 - tree.clientWidth));
}

/** Árbol de carpetas, como el panel izquierdo del Explorador. */
export function FolderTree({ side, tab, path, entries, onGo, base }: Props) {
  // Fuera de la carpeta del sitio hace falta el árbol entero.
  const start = base && base !== "/" && isInside(side, path, base) ? base : null;
  const prefix = useId();
  const plain = useCallback((path: string) => plainPath(side, path), [side]);
  const keyOf = useCallback(
    (root: number, path: string) => `${prefix}${root}|${plain(path)}`,
    [prefix, plain],
  );
  const [roots, setRoots] = useState<Folder[]>([]);
  const [children, setChildren] = useState<Record<string, Folder[]>>({});
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [root, setRoot] = useState(-1);
  const [cursor, setCursor] = useState<string | null>(null);
  const childrenRef = useRef(children);
  childrenRef.current = children;

  useEffect(() => {
    if (side === "local") void api.localPlaces().then(setRoots);
    else if (start) {
      setOpen((all) => new Set(all).add(keyOf(0, start)));
      setRoots([{ name: start.split("/").pop()!, path: start, expandable: true, kind: "server" }]);
    } else setRoots(ROOT);
  }, [side, start, keyOf]);

  const read = useCallback(async (folder: string) => {
    // Una carpeta sin permiso de lectura se queda sin rama, igual que en el Explorador.
    const reading =
      side === "local"
        ? api.localFolders(folder)
        : api.listRemote(tab, folder).then(({ entries }) => foldersOf(folder, entries));
    const found = await reading.catch(() => []);
    found.sort((a, b) => collator.compare(a.name, b.name));
    setChildren((all) => ({ ...all, [plain(folder)]: found }));
    return found;
  }, [side, tab, plain]);

  const expand = useCallback(
    (key: string, folder: string) => {
      setOpen((all) => new Set(all).add(key));
      void read(folder);
    },
    [read],
  );

  const collapse = (key: string) =>
    setOpen((all) => {
      const next = new Set(all);
      next.delete(key);
      return next;
    });

  // Sigue al panel: despliega las carpetas que llevan hasta la actual.
  useEffect(() => {
    if (!path || roots.length === 0) return;
    let current = true;
    const inside = (i: number) => roots[i] !== undefined && isInside(side, path, roots[i].path);
    let start = root;
    if (!inside(start)) {
      const candidates = roots.map((_, i) => i).filter(inside);
      candidates.sort((a, b) => roots[b]!.path.length - roots[a]!.path.length);
      start = candidates[0] ?? -1;
      setRoot(start);
    }
    if (start < 0) return;
    void (async () => {
      let at = roots[start]!;
      while (plain(at.path) !== plain(path)) {
        const found: Folder[] = childrenRef.current[plain(at.path)] ?? (await read(at.path));
        if (!current) return;
        const key = keyOf(start, at.path);
        setOpen((all) => (all.has(key) ? all : new Set(all).add(key)));
        let next = found.find((f) => isInside(side, path, f.path));
        if (!next) {
          if (side === "local") break;
          // Hay servidores que no dejan ver las carpetas de arriba: se pone al menos el camino.
          const name = path.slice(at.path.length).split("/").find(Boolean)!;
          next = { name, path: childPath(at.path, name), expandable: true, kind: "folder" };
          const known = [...found, next];
          const parent = plain(at.path);
          setChildren((all) => ({ ...all, [parent]: known }));
        }
        at = next;
      }
      setCursor(keyOf(start, at.path));
    })();
    return () => {
      current = false;
    };
    // `root` solo cambia al pulsar en otra rama, y entonces también cambia la carpeta.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, roots, read, keyOf, plain, side]);

  // El panel ha vuelto a leer la carpeta: puede haber subcarpetas nuevas, o faltar alguna.
  useEffect(() => {
    if (!path) return;
    if (side === "remote") {
      const found = foldersOf(path, entries);
      found.sort((a, b) => collator.compare(a.name, b.name));
      setChildren((all) => ({ ...all, [path]: found }));
    } else if (childrenRef.current[plain(path)]) void read(path);
  }, [path, entries, read, plain, side]);

  const nodes = useMemo(() => {
    const visible: Node[] = [];
    const add = (folder: Folder, at: number, depth: number) => {
      const key = keyOf(at, folder.path);
      visible.push({ key, root: at, depth, folder });
      if (open.has(key)) children[plain(folder.path)]?.forEach((f) => add(f, at, depth + 1));
    };
    roots.forEach((folder, i) => add(folder, i, 0));
    return visible;
  }, [roots, children, open, keyOf, plain]);

  // Mientras se cargan las carpetas de alrededor la actual se mueve: hay que seguirla hasta que se
  // toque el árbol.
  const follow = useRef(true);
  useEffect(() => {
    follow.current = true;
  }, [path]);
  useEffect(() => {
    if (cursor) reveal(cursor);
  }, [cursor]);
  useEffect(() => {
    if (cursor && follow.current) reveal(cursor);
  }, [cursor, nodes]);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const resized = new ResizeObserver(() => {
      if (cursor && follow.current) reveal(cursor);
    });
    resized.observe(box.current!);
    return () => resized.disconnect();
  }, [cursor]);
  const touched = () => {
    follow.current = false;
  };

  const go = (node: Node) => {
    setRoot(node.root);
    setCursor(node.key);
    onGo(node.folder.path);
  };

  const hasBranch = ({ folder }: Node) =>
    children[plain(folder.path)]?.length !== 0 && folder.expandable;

  const keyDown = (event: KeyboardEvent) => {
    const at = nodes.findIndex((n) => n.key === cursor);
    const node = nodes[at];
    if (event.key === "ArrowDown") setCursor(nodes[Math.min(at + 1, nodes.length - 1)]?.key ?? null);
    else if (event.key === "ArrowUp") setCursor(nodes[Math.max(at - 1, 0)]?.key ?? null);
    else if (!node) return;
    else if (event.key === "Enter" || event.key === " ") go(node);
    else if (event.key === "ArrowRight") {
      if (open.has(node.key)) setCursor(nodes[at + 1]?.key ?? node.key);
      else if (hasBranch(node)) expand(node.key, node.folder.path);
    } else if (event.key === "ArrowLeft") {
      if (open.has(node.key)) collapse(node.key);
      else {
        const parent = nodes.slice(0, at).findLast((n) => n.depth < node.depth);
        if (parent) setCursor(parent.key);
      }
    } else return;
    event.preventDefault();
  };

  const selected = keyOf(root, path);
  return (
    <div
      ref={box}
      className="tree"
      role="tree"
      aria-label={side === "local" ? "Carpetas de este equipo" : "Carpetas del servidor"}
      aria-activedescendant={cursor ?? undefined}
      tabIndex={0}
      onWheel={touched}
      onPointerDown={touched}
      onKeyDown={keyDown}
    >
      {nodes.map((node, i) => {
        const { key, folder, depth } = node;
        const isOpen = open.has(key);
        const firstDrive = folder.kind === "drive" && nodes[i - 1] && roots[node.root - 1]?.kind !== "drive";
        return (
          <div
            key={key}
            id={key}
            role="treeitem"
            aria-level={depth + 1}
            aria-expanded={hasBranch(node) ? isOpen : undefined}
            aria-selected={key === selected}
            className={`branch${key === cursor ? " cursor" : ""}${firstDrive ? " apart" : ""}`}
            style={{ paddingLeft: 4 + depth * 14 }}
            data-path={folder.path}
            title={folder.path}
            onClick={() => go(node)}
            onDoubleClick={() => (isOpen ? collapse(key) : hasBranch(node) && expand(key, folder.path))}
          >
            <span
              className={`twist${isOpen ? " open" : ""}`}
              onDoubleClick={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                if (isOpen) collapse(key);
                else if (hasBranch(node)) expand(key, folder.path);
              }}
            >
              {hasBranch(node) && <Icon name="chevron" />}
            </span>
            <Icon name={folder.kind} />
            <span className="branch-name">{folder.name}</span>
          </div>
        );
      })}
    </div>
  );
}
