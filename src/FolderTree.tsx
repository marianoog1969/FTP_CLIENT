import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { api, type Entry, type Folder } from "./api";
import { Icon } from "./Icon";
import { isInside } from "./paths";

interface Props {
  /** Carpeta abierta en el panel. */
  path: string;
  /** Contenido de esa carpeta: cuando cambia, su rama se vuelve a leer. */
  entries: Entry[];
  onGo: (path: string) => void;
}

interface Node {
  /** Una carpeta puede aparecer dos veces: en «Documentos» y dentro de su unidad. */
  key: string;
  root: number;
  depth: number;
  folder: Folder;
}

const collator = new Intl.Collator("es", { numeric: true, sensitivity: "base" });
const keyOf = (root: number, path: string) => `${root}|${path.toLowerCase()}`;

/** Árbol de carpetas de este equipo, como el panel izquierdo del Explorador. */
export function FolderTree({ path, entries, onGo }: Props) {
  const [roots, setRoots] = useState<Folder[]>([]);
  const [children, setChildren] = useState<Record<string, Folder[]>>({});
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [root, setRoot] = useState(-1);
  const [cursor, setCursor] = useState<string | null>(null);
  const childrenRef = useRef(children);
  childrenRef.current = children;

  useEffect(() => {
    void api.localPlaces().then(setRoots);
  }, []);

  const read = useCallback(async (folder: string) => {
    // Una carpeta sin permiso de lectura se queda sin rama, igual que en el Explorador.
    const found = await api.localFolders(folder).catch(() => []);
    found.sort((a, b) => collator.compare(a.name, b.name));
    setChildren((all) => ({ ...all, [folder.toLowerCase()]: found }));
    return found;
  }, []);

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
    const inside = (i: number) => roots[i] !== undefined && isInside(path, roots[i].path);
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
      while (at.path.toLowerCase() !== path.toLowerCase()) {
        const found = childrenRef.current[at.path.toLowerCase()] ?? (await read(at.path));
        if (!current) return;
        const key = keyOf(start, at.path);
        setOpen((all) => (all.has(key) ? all : new Set(all).add(key)));
        const next = found.find((f) => isInside(path, f.path));
        if (!next) break;
        at = next;
      }
      setCursor(keyOf(start, at.path));
    })();
    return () => {
      current = false;
    };
    // `root` solo cambia al pulsar en otra rama, y entonces también cambia la carpeta.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, roots, read]);

  // El panel ha vuelto a leer la carpeta: puede haber subcarpetas nuevas, o faltar alguna.
  useEffect(() => {
    if (path && childrenRef.current[path.toLowerCase()]) void read(path);
  }, [path, entries, read]);

  const nodes = useMemo(() => {
    const visible: Node[] = [];
    const add = (folder: Folder, at: number, depth: number) => {
      const key = keyOf(at, folder.path);
      visible.push({ key, root: at, depth, folder });
      if (open.has(key)) children[folder.path.toLowerCase()]?.forEach((f) => add(f, at, depth + 1));
    };
    roots.forEach((folder, i) => add(folder, i, 0));
    return visible;
  }, [roots, children, open]);

  useEffect(() => {
    if (cursor) document.getElementById(cursor)?.scrollIntoView({ block: "nearest" });
  }, [cursor]);

  const go = (node: Node) => {
    setRoot(node.root);
    setCursor(node.key);
    onGo(node.folder.path);
  };

  const hasBranch = ({ folder }: Node) =>
    children[folder.path.toLowerCase()]?.length !== 0 && folder.expandable;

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
      className="tree"
      role="tree"
      aria-label="Carpetas de este equipo"
      aria-activedescendant={cursor ?? undefined}
      tabIndex={0}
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
