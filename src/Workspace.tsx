import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import type { Draft } from "./Activity";
import {
  api,
  asError,
  errorText,
  isOpen,
  type ConnectParams,
  type Direction,
  type Entry,
  type Favorites,
  type Job,
  type Listing,
  type OnConflict,
  type Prepared,
  type Scope,
  type Site,
  type Task,
  type TransferRequest,
  type Untrusted,
} from "./api";
import { copiedFiles, copyFiles } from "./clipboard";
import { siteColor } from "./colors";
import { compare, MARK_SIGNS, type Mark } from "./compare";
import {
  ConfirmDialog,
  ConflictDialog,
  NameDialog,
  NameList,
  parsePermissions,
  PasswordDialog,
  PermissionsDialog,
  ProblemsDialog,
  TrustDialog,
} from "./Dialogs";
import { FilePane } from "./FilePane";
import { FolderTree } from "./FolderTree";
import { count } from "./format";
import { Icon } from "./Icon";
import { idea } from "./ideas";
import type { MenuItem } from "./Menu";
import type { Command } from "./Palette";
import { childPath, isInside, other, remoteParent, type Side } from "./paths";
import { setTree, TREE_WIDTH, usePrefs } from "./prefs";
import { PreviewDialog } from "./PreviewDialog";
import { PropertiesDialog } from "./PropertiesDialog";
import { PROTOCOLS, type Server } from "./protocols";
import { SearchDialog } from "./SearchDialog";
import { StartPage } from "./StartPage";
import { SyncDialog } from "./SyncDialog";
import { useNarrow } from "./useNarrow";

interface PaneState extends Listing {
  loading: boolean;
  busy: string | null;
  error: string | null;
}

type Dialog =
  | { type: "trust"; info: Untrusted; retry: (accept: string) => void }
  | { type: "password"; site: Site; error: string | null }
  | { type: "conflict"; prepared: Prepared; answer: (choice: OnConflict | null) => void }
  | { type: "folder"; side: Side }
  | { type: "rename"; side: Side; name: string }
  | { type: "delete"; side: Side; names: string[] }
  | { type: "permissions"; names: string[] }
  | { type: "problems"; title: string; problems: string[] }
  | { type: "sync" }
  | { type: "search"; side: Side }
  | { type: "preview"; side: Side; name: string }
  | { type: "properties"; side: Side; dir: string; entries: Entry[] }
  | { type: "compress"; names: string[] }
  | null;

/** Estado de una pestaña que interesa fuera de ella. */
export interface TabInfo {
  server: Server | null;
  busy: boolean;
}

interface Props {
  tab: number;
  visible: boolean;
  editor: string;
  onInfo: (tab: number, info: TabInfo) => void;
  onLog: (tab: number, line: string) => void;
  onDraft: (key: number, draft: Draft | null) => void;
  onSchedule: (draft: Partial<Task>) => void;
  /** Sitio con el que conectar en cuanto se pida desde fuera. */
  start?: Site;
  /** Aquí deja la pestaña lo que se puede hacer en ella. */
  commands: Record<number, () => Command[]>;
}

const EMPTY: PaneState = {
  path: "",
  entries: [],
  exactTimes: false,
  loading: false,
  busy: null,
  error: null,
};
const READ_ONLY = "Este sitio es de solo lectura.";
const SIDES: Side[] = ["local", "remote"];
/** Lo que dura a la vista un aviso breve. */
const FLASH = 4000;
/** Se ha cambiado algo en el servidor desde fuera de la pestaña que lleva en `detail`. */
export const REMOTE_CHANGED = "servidor-cambiado";
let nextDraft = 1;

/** Resumen de las diferencias de un panel, como «2 más recientes». */
const COUNTED: Record<Mark, [string, string]> = {
  only: ["solo está aquí", "solo están aquí"],
  newer: ["más reciente", "más recientes"],
  older: ["más antiguo", "más antiguos"],
  different: ["distinto", "distintos"],
};
function tally(marks: Iterable<Mark>): string {
  const all = [...marks];
  const parts = (Object.keys(COUNTED) as Mark[]).flatMap((mark) => {
    const n = all.filter((m) => m === mark).length;
    return n > 0 ? [count(n, ...COUNTED[mark])] : [];
  });
  return parts.join(", ") || "sin diferencias";
}

/** El mismo resumen, que además explica los signos de las listas. */
function Legend({ marks }: { marks: Mark[] }) {
  const parts = (Object.keys(COUNTED) as Mark[]).filter((m) => marks.includes(m));
  if (parts.length === 0) return "sin diferencias";
  return parts.map((mark) => (
    <span key={mark} className={`legend mark-${mark}`}>
      <em className="sign">{MARK_SIGNS[mark]}</em>
      {count(marks.filter((m) => m === mark).length, ...COUNTED[mark])}
    </span>
  ));
}

export function Workspace({ tab, visible, editor, onInfo, onLog, onDraft, onSchedule, start, commands }: Props) {
  const [panes, setPanes] = useState<Record<Side, PaneState>>({ local: EMPTY, remote: EMPTY });
  const [selection, setSelection] = useState<Record<Side, string[]>>({ local: [], remote: [] });
  const [drives, setDrives] = useState<string[]>([]);
  const [server, setServer] = useState<Server | null>(null);
  const [connecting, setConnecting] = useState(false);
  const [connectError, setConnectError] = useState<string | null>(null);
  const [dialog, setDialog] = useState<Dialog>(null);
  const { tree } = usePrefs();
  const [favorites, setFavorites] = useState<Favorites | null>(null);
  const [comparing, setComparing] = useState(false);
  const [onlyDifferent, setOnlyDifferent] = useState(false);
  const narrow = useNarrow();
  // Panel que se ve cuando no caben los dos.
  const [shown, setShown] = useState<Side>("local");
  // Carpeta en la que empieza el sitio.
  const [base, setBase] = useState<string | undefined>();
  // Carpetas que se corresponden, mientras se navega en paralelo.
  const [linked, setLinked] = useState<Record<Side, string> | null>(null);
  const [message, setMessage] = useState<{ side: Side; text: string } | null>(null);
  // Elemento que hay que dejar a la vista cuando se cargue su carpeta.
  const [reveal, setReveal] = useState<Record<Side, { name: string } | null>>({
    local: null,
    remote: null,
  });

  const panesRef = useRef(panes);
  panesRef.current = panes;
  const connected = useRef(false);
  connected.current = server !== null;
  const canUpload = server !== null && !server.readOnly;
  const alive = useRef(true);
  // Descarta las respuestas que llegan después de haber ido a otra carpeta.
  const visit = useRef({ local: 0, remote: 0 });
  const asking = useRef<Promise<unknown>>(Promise.resolve());

  const patchPane = useCallback((side: Side, patch: Partial<PaneState>) => {
    setPanes((p) => ({ ...p, [side]: { ...p[side], ...patch } }));
  }, []);

  const select = useCallback((side: Side, names: string[]) => {
    setSelection((s) => ({ ...s, [side]: names }));
  }, []);

  const show = useCallback(
    (side: Side, name: string) => {
      select(side, [name]);
      setReveal((r) => ({ ...r, [side]: { name } }));
    },
    [select],
  );

  const flash = useCallback((side: Side, text: string) => setMessage({ side, text }), []);
  useEffect(() => {
    if (!message) return;
    const timer = setTimeout(() => setMessage(null), FLASH);
    return () => clearTimeout(timer);
  }, [message]);

  const load = useCallback(
    async (side: Side, request: () => Promise<Listing>): Promise<string | null> => {
      const turn = ++visit.current[side];
      patchPane(side, { loading: true, error: null });
      try {
        const listing = await request();
        if (turn !== visit.current[side]) return null;
        const moved = listing.path !== panesRef.current[side].path;
        patchPane(side, { ...listing, loading: false });
        if (moved) select(side, []);
        else {
          const names = new Set(listing.entries.map((e) => e.name));
          setSelection((s) => ({ ...s, [side]: s[side].filter((n) => names.has(n)) }));
        }
        return listing.path;
      } catch (e) {
        if (turn !== visit.current[side]) return null;
        patchPane(side, { loading: false, error: errorText(e) });
        return null;
      }
    },
    [patchPane, select],
  );

  const goTo = useCallback(
    (side: Side, path: string) =>
      load(side, () => (side === "local" ? api.listLocal(path) : api.listRemote(tab, path))),
    [load, tab],
  );

  const goUp = useCallback(
    (side: Side) => {
      const { path } = panesRef.current[side];
      return load(side, () =>
        side === "local" ? api.listLocal(path, true) : api.listRemote(tab, remoteParent(path)),
      );
    },
    [load, tab],
  );

  /** Al navegar en paralelo, abre en el otro panel la carpeta que corresponde a la de este. */
  const follow = async (side: Side, going: Promise<string | null>) => {
    const path = await going;
    if (!path || !linked || !isInside(side, path, linked[side])) return;
    const parts = path.slice(linked[side].length).split(/[\\/]/).filter(Boolean);
    const target = parts.reduce(childPath, linked[other(side)]);
    if (target === panesRef.current[other(side)].path) return;
    try {
      const listing = await (side === "remote" ? api.listLocal(target) : api.listRemote(tab, target));
      await load(other(side), () => Promise.resolve(listing));
      flash(other(side), "Abierta a la vez que en el otro panel");
    } catch {
      flash(other(side), `Aquí no está la carpeta «${parts.at(-1) ?? target}»`);
    }
  };

  const refresh = useCallback((side: Side) => goTo(side, panesRef.current[side].path), [goTo]);

  useEffect(() => {
    void api.localStart().then((first) => {
      setDrives(first.drives);
      if (panesRef.current.local.path === "") void goTo("local", first.path);
    });
  }, [goTo]);

  // Al cerrar la pestaña se cierra su conexión, aunque estuviera a medio abrir.
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      void api.disconnect(tab);
    };
  }, [tab]);

  const siteId = server?.siteId ?? null;
  useEffect(() => {
    setFavorites(null);
    if (siteId) void api.getFavorites(siteId).then(setFavorites);
  }, [siteId]);
  const changeFavorites = (side: Side, paths: string[]) => {
    if (!siteId || !favorites) return;
    const next = { ...favorites, [side]: paths };
    setFavorites(next);
    void api.setFavorites(siteId, next).catch((e) => flash(side, errorText(e)));
  };

  useEffect(() => {
    onInfo(tab, { server, busy: connecting });
  }, [tab, server, connecting, onInfo]);

  // Cuando una transferencia acaba o se detiene, su carpeta de destino ha cambiado.
  useEffect(() => {
    const stop = listen<Job>("transfer", ({ payload: job }) => {
      if (job.state !== "paused" && isOpen(job)) return;
      if (job.direction === "download") void refresh("local");
      else if (job.tab === tab && connected.current) void refresh("remote");
    });
    return () => void stop.then((f) => f());
  }, [tab, refresh]);

  useEffect(() => {
    const changed = (e: Event) => {
      if ((e as CustomEvent<number>).detail === tab && connected.current) void refresh("remote");
    };
    window.addEventListener(REMOTE_CHANGED, changed);
    return () => window.removeEventListener(REMOTE_CHANGED, changed);
  }, [tab, refresh]);

  /** Parte común de conectar a mano y desde un sitio. */
  const enter = useCallback(
    async (next: Server, request: () => Promise<Listing | null>, onError: (e: unknown) => boolean) => {
      setConnecting(true);
      setConnectError(null);
      try {
        const listing = await request();
        if (!alive.current) {
          void api.disconnect(tab);
          return false;
        }
        if (!listing) return false;
        visit.current.remote++;
        patchPane("remote", { ...EMPTY, ...listing });
        select("remote", []);
        setServer(next);
        setBase(listing.path);
        setLinked(null);
        return true;
      } catch (e) {
        if (alive.current && !onError(e)) {
          setConnectError(errorText(e));
          onLog(tab, errorText(e));
        }
        return false;
      } finally {
        setConnecting(false);
      }
    },
    [onLog, patchPane, select, tab],
  );

  const connect = useCallback(
    async (params: ConnectParams, accept: string | null = null) => {
      // La contraseña no se guarda en la interfaz.
      const { protocol, host, user } = params;
      const next = { protocol, host, user, site: null, siteId: null, color: null, readOnly: false };
      await enter(next, () => api.connect(tab, params, accept), (e) => {
        const info = asError(e);
        if (info.kind !== "untrusted") return false;
        setDialog({ type: "trust", info, retry: (accept) => void connect(params, accept) });
        return true;
      });
    },
    [enter, tab],
  );

  const connectSite = useCallback(
    async (
      site: Site,
      password: string | null = null,
      remember = false,
      accept: string | null = null,
    ): Promise<void> => {
      const request = async () => {
        const listing = await api.connectSite(tab, site.id, password, accept);
        if (!listing) setDialog({ type: "password", site, error: null });
        return listing;
      };
      const { protocol, host, user, name, id, color, readOnly } = site;
      const next = { protocol, host, user, site: name, siteId: id, color, readOnly };
      const entered = await enter(next, request, (e) => {
        const info = asError(e);
        if (info.kind === "untrusted") {
          const retry = (accept: string) => void connectSite(site, password, remember, accept);
          setDialog({ type: "trust", info, retry });
          return true;
        }
        if (info.kind === "auth") {
          setDialog({ type: "password", site, error: info.message });
          return true;
        }
        return false;
      });
      if (!entered) return;
      if (site.localDir) void goTo("local", site.localDir);
      if (remember && password) {
        await api.saveSite(site, password).catch((e) => onLog(tab, errorText(e)));
      }
    },
    [enter, goTo, onLog, tab],
  );

  const started = useRef<Site | undefined>(undefined);
  useEffect(() => {
    if (!start || started.current === start) return;
    started.current = start;
    void connectSite(start);
  }, [start, connectSite]);

  const disconnect = useCallback(async () => {
    visit.current.remote++;
    setServer(null);
    setComparing(false);
    patchPane("remote", EMPTY);
    select("remote", []);
    await api.disconnect(tab);
    onLog(tab, "Desconectado");
  }, [onLog, patchPane, select, tab]);

  const transfer = useCallback(
    async (request: TransferRequest, from = tab) => {
      // Lo copiado en otra pestaña se baja con la conexión de aquella.
      if ((from === tab && !connected.current) || request.names.length === 0) return;
      const { direction, names } = request;
      const key = nextDraft++;
      const label = names.length === 1 ? names[0]! : count(names.length, "elemento", "elementos");
      onDraft(key, { key, direction, label, error: null });
      try {
        const prepared = await api.prepare(from, request);
        let mode: OnConflict | null = "overwrite";
        if (prepared.conflicts.length > 0) {
          // Si dos transferencias tienen que preguntar, lo hacen por turnos.
          const question = asking.current.then(() =>
            new Promise<OnConflict | null>((answer) =>
              setDialog({ type: "conflict", prepared, answer }),
            ).finally(() => setDialog(null)),
          );
          asking.current = question;
          mode = await question;
        }
        if (mode === null) await api.remove(prepared.id);
        else await api.start(prepared.id, mode);
        onDraft(key, null);
      } catch (e) {
        onDraft(key, { key, direction, label, error: errorText(e) });
      }
    },
    [onDraft, tab],
  );

  const send = useCallback(
    (from: Side, names: string[], target?: string) => {
      const direction: Direction = from === "local" ? "upload" : "download";
      return transfer({
        direction,
        sourceDir: panesRef.current[from].path,
        names,
        targetDir: target ?? panesRef.current[other(from)].path,
      });
    },
    [transfer],
  );

  const copy = (side: Side, names: string[]) => {
    copyFiles({ tab, side, dir: panesRef.current[side].path, names });
    flash(side, `${count(names.length, "elemento copiado", "elementos copiados")}. Pega en el otro panel.`);
  };
  const paste = (side: Side) => {
    const clip = copiedFiles();
    if (!clip) return flash(side, "No hay nada copiado.");
    if (clip.side === side) return flash(side, "Esto se pega en el otro panel.");
    if (side === "remote" && !canUpload) return flash(side, READ_ONLY);
    const direction: Direction = side === "remote" ? "upload" : "download";
    const targetDir = panesRef.current[side].path;
    const request = { direction, sourceDir: clip.dir, names: clip.names, targetDir };
    void transfer(request, side === "local" ? clip.tab : tab);
  };

  /** Lo que se suelta fuera de la ventana se baja a la carpeta del Explorador que haya debajo. */
  const dropOutside = async (names: string[]) => {
    const sourceDir = panesRef.current.remote.path;
    try {
      const targetDir = await api.dropFolder();
      if (targetDir) await transfer({ direction: "download", sourceDir, names, targetDir });
    } catch (e) {
      flash("remote", errorText(e));
    }
  };

  // Archivos arrastrados desde el Explorador de Windows.
  const [dropping, setDropping] = useState(false);
  useEffect(() => {
    if (!visible) return;
    const stop = getCurrentWebview().onDragDropEvent(async ({ payload }) => {
      if (payload.type === "leave") return setDropping(false);
      const x = payload.position.x / window.devicePixelRatio;
      const y = payload.position.y / window.devicePixelRatio;
      const target = document.elementFromPoint(x, y);
      const over = target?.closest("[data-pane=remote]") != null && canUpload;
      setDropping(over && payload.type !== "drop");
      if (!over || payload.type !== "drop") return;
      const targetDir =
        target?.closest<HTMLElement>("[data-path]")?.dataset.path ?? panesRef.current.remote.path;
      const groups = new Map<string, string[]>();
      for (const [dir, name] of await api.splitPaths(payload.paths)) {
        groups.set(dir, [...(groups.get(dir) ?? []), name]);
      }
      for (const [sourceDir, names] of groups) {
        await transfer({ direction: "upload", sourceDir, names, targetDir });
      }
    });
    return () => void stop.then((f) => f());
  }, [transfer, visible, canUpload]);

  const createFolder = async (side: Side, name: string) => {
    const { path } = panes[side];
    await (side === "local" ? api.makeLocalDir(path, name) : api.makeRemoteDir(tab, path, name));
    setDialog(null);
    await refresh(side);
    show(side, name);
  };

  const rename = async (side: Side, from: string, to: string) => {
    const { path } = panes[side];
    await (side === "local" ? api.renameLocal(path, from, to) : api.renameRemote(tab, path, from, to));
    setDialog(null);
    await refresh(side);
    show(side, to);
  };

  /** Hace algo largo sobre un panel y enseña lo que haya fallado. */
  const work = async (side: Side, busy: string, title: string, action: () => Promise<string[]>) => {
    patchPane(side, { busy });
    let problems: string[];
    try {
      problems = await action();
    } catch (e) {
      problems = [errorText(e)];
    }
    patchPane(side, { busy: null });
    if (problems.length > 0) setDialog({ type: "problems", title, problems });
    if (side === "local" || connected.current) await refresh(side);
  };

  const remove = (side: Side, names: string[]) => {
    const { path } = panes[side];
    setDialog(null);
    void work(side, "Borrando…", "No se ha borrado todo", async () => {
      if (side === "remote") return (await api.deleteRemote(tab, path, names)).problems;
      await api.deleteLocal(path, names);
      return [];
    });
  };

  const changePermissions = async (names: string[], mode: number, scope: Scope) => {
    const report = await api.changePermissions(tab, panes.remote.path, names, mode, scope);
    setDialog(
      report.problems.length > 0
        ? { type: "problems", title: "No se han cambiado todos los permisos", problems: report.problems }
        : null,
    );
    await refresh("remote");
  };

  const edit = (name: string) =>
    void work("remote", `Abriendo ${name}…`, `No se puede editar ${name}`, async () => {
      await api.edit(tab, panes.remote.path, name, editor || null);
      return [];
    });

  const compress = async (names: string[], typed: string) => {
    const { path } = panes.local;
    setDialog(null);
    void work("local", "Comprimiendo…", "No se ha podido comprimir", async () => {
      // Si ya hay uno con ese nombre, se crea con otro.
      const name = await api.compress(path, names, typed);
      setReveal((r) => ({ ...r, local: { name } }));
      return [];
    });
  };
  const extract = (name: string) =>
    void work("local", `Descomprimiendo ${name}…`, "No se ha podido descomprimir", async () => {
      const folder = await api.extract(panes.local.path, name);
      setReveal((r) => ({ ...r, local: { name: folder } }));
      return [];
    });
  const { path: localPath } = panes.local;
  const readPermissions = useCallback(
    (names: string[]) => api.localPermissions(localPath, names),
    [localPath],
  );

  const marks = useMemo(
    () => (comparing ? compare(panes.local, panes.remote) : null),
    [comparing, panes.local, panes.remote],
  );

  const resizeTree = (side: Side, event: PointerEvent) => {
    const from = event.clientX;
    const width = tree[side];
    const move = (e: globalThis.PointerEvent) => {
      setTree(side, Math.min(480, Math.max(110, width + e.clientX - from)));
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
  const treeButton = (side: Side) => {
    const open = tree[side] > 0;
    return (
      <button
        type="button"
        className="tool"
        title={open ? "Ocultar el árbol de carpetas" : "Mostrar el árbol de carpetas"}
        aria-label="Árbol de carpetas"
        aria-pressed={open}
        onClick={() => setTree(side, open ? 0 : TREE_WIDTH[side])}
      >
        <Icon name="tree" />
      </button>
    );
  };

  const moreItems = (side: Side): MenuItem[] => [
    {
      label: "Árbol de carpetas",
      checked: tree[side] > 0,
      run: () => setTree(side, tree[side] > 0 ? 0 : TREE_WIDTH[side]),
    },
  ];

  commands[tab] = () => {
    if (!server) return [];
    const folders = SIDES.flatMap((side) =>
      panes[side].entries
        .filter((e) => e.kind === "dir")
        .map((e): Command => {
          const path = childPath(panes[side].path, e.name);
          const run = () => void goTo(side, path);
          return { group: "Carpetas", icon: "folder", label: e.name, detail: `${side === "local" ? "Este equipo" : "Servidor"}, ${path}`, run };
        }),
    );
    const action = (icon: Command["icon"], label: string, run: () => void, keys?: string): Command => ({
      group: "Acciones", icon, label, run, keys,
    });
    return [
      ...folders,
      action("sync", "Sincronizar las dos carpetas", () => setDialog({ type: "sync" })),
      action("compare", "Comparar las dos carpetas", () => setComparing(!comparing)),
      action("find", "Buscar en el servidor", () => setDialog({ type: "search", side: "remote" })),
      action("newFolder", "Nueva carpeta en el servidor", () => setDialog({ type: "folder", side: "remote" })),
      action("close", "Desconectar", () => void disconnect()),
    ];
  };

  const localHead = (
    <>
      <Icon name="computer" />
      <h2>Este equipo</h2>
      <span className="gap" />
      {!narrow && !idea(42) && treeButton("local")}
    </>
  );
  const unsafe = server?.protocol === "ftp";
  const remoteHead = server && (
    <>
      <Icon name="server" />
      <h2 title={`${server.user}@${server.host}`}>{server.site ?? server.host}</h2>
      <span
        className={`safety${unsafe ? " unsafe" : ""}`}
        title={unsafe ? "La contraseña y los archivos viajan sin cifrar" : "Conexión cifrada"}
      >
        <Icon name={unsafe ? "unlock" : "lock"} />
        {PROTOCOLS[server.protocol].label}
      </span>
      {server.readOnly && (
        <span className="badge" title="Este sitio no deja subir, borrar ni cambiar nada">
          Solo lectura
        </span>
      )}
      <span className="account">
        {server.user}@{server.host}
      </span>
      <button type="button" onClick={() => setDialog({ type: "sync" })}>
        <Icon name="sync" />
        Sincronizar
      </button>
      <button type="button" onClick={() => void disconnect()}>
        Desconectar
      </button>
      {!narrow && !idea(42) && treeButton("remote")}
    </>
  );

  /** Los envíos salen del centro: la flecha y el color dicen hacia qué lado va la copia. */
  const sendButton = (from: Side) => {
    const names = selection[from];
    const verb = from === "local" ? "Subir" : "Bajar";
    const locked = from === "local" && !canUpload;
    return (
      <button
        type="button"
        className={`send to-${other(from)}`}
        disabled={names.length === 0 || locked}
        title={
          locked ? READ_ONLY : names.length === 0 ? `Selecciona algo para ${verb.toLowerCase()}` : undefined
        }
        onClick={() => void send(from, names)}
      >
        <Icon name={from === "local" ? "upload" : "download"} />
        {verb}
      </button>
    );
  };

  const pane = (side: Side) => (
    <FilePane
      side={side}
      {...panes[side]}
      title={side === "local" ? "Este equipo" : (server?.site ?? server?.host ?? "Servidor")}
      active={side === "local" || server !== null}
      // El árbol ya enseña las unidades.
      drives={side === "local" && (narrow || tree.local === 0) ? drives : []}
      dropping={side === "remote" && dropping}
      selected={selection[side]}
      onSelect={(names) => select(side, names)}
      onGo={(path) => void follow(side, goTo(side, path))}
      onOpen={(name) => void follow(side, goTo(side, childPath(panes[side].path, name)))}
      onUp={() => void follow(side, goUp(side))}
      more={moreItems(side)}
      onRefresh={() => void refresh(side)}
      onNewFolder={() => setDialog({ type: "folder", side })}
      onRename={(name) => setDialog({ type: "rename", side, name })}
      onDelete={(names) => setDialog({ type: "delete", side, names })}
      onEdit={side === "remote" && canUpload ? edit : undefined}
      onPermissions={
        side === "remote" && canUpload
          ? (names) => setDialog({ type: "permissions", names })
          : undefined
      }
      locked={side === "remote" && !canUpload}
      onSearch={() => setDialog({ type: "search", side })}
      onPreview={(name) => setDialog({ type: "preview", side, name })}
      onProperties={(names) => {
        const { path: dir, entries } = panes[side];
        setDialog({ type: "properties", side, dir, entries: entries.filter((e) => names.includes(e.name)) });
      }}
      onCopy={(names) => copy(side, names)}
      onPaste={() => paste(side)}
      onCompress={side === "local" ? (names) => setDialog({ type: "compress", names }) : undefined}
      onExtract={side === "local" ? extract : undefined}
      onDropOutside={side === "remote" ? (names) => void dropOutside(names) : undefined}
      readPermissions={side === "local" ? readPermissions : undefined}
      favorites={favorites?.[side]}
      onFavorites={(paths) => changeFavorites(side, paths)}
      marks={marks?.[side] ?? null}
      onlyDifferent={onlyDifferent}
      message={message?.side === side ? message.text : null}
      reveal={reveal[side]}
      onSend={(names, target) => void send(side, names, target)}
      canSend={side === "local" ? canUpload : server !== null}
      head={side === "local" ? localHead : remoteHead}
      aside={
        !narrow && tree[side] > 0 && (
          <>
            <div className="tree-box" style={{ width: tree[side] }}>
              <FolderTree
                side={side}
                tab={tab}
                path={panes[side].path}
                entries={panes[side].entries}
                onGo={(path) => void follow(side, goTo(side, path))}
                base={idea(35) && side === "remote" ? base : undefined}
              />
            </div>
            <div className="splitter" onPointerDown={(e) => resizeTree(side, e)} />
          </>
        )
      }
    />
  );

  const close = () => setDialog(null);
  return (
    <div className="workspace" hidden={!visible}>
      {server ? (
        <>
          {marks && (
            <div className="compare-bar">
              {SIDES.map((side) => (
                <span key={side}>
                  <strong>{side === "local" ? "Este equipo" : "Servidor"}:</strong>{" "}
                  {idea(34) ? <Legend marks={[...marks[side].values()]} /> : tally(marks[side].values())}
                </span>
              ))}
              {!(panes.local.exactTimes && panes.remote.exactTimes) && (
                <span title="El servidor no da la hora exacta de los archivos">
                  Solo se comparan los tamaños.
                </span>
              )}
              <span className="gap" />
              <label className="check">
                <input
                  type="checkbox"
                  checked={onlyDifferent}
                  onChange={(e) => setOnlyDifferent(e.target.checked)}
                />
                Ver solo las diferencias
              </label>
            </div>
          )}
          {narrow && (
            <div className="switch" role="tablist" aria-label="Panel a la vista">
              {SIDES.map((side) => (
                // Lleva `data-pane` para que se pueda soltar encima lo que se arrastra.
                <button
                  key={side}
                  type="button"
                  role="tab"
                  data-pane={side}
                  className={side}
                  aria-selected={shown === side}
                  onClick={() => setShown(side)}
                >
                  <Icon name={side === "local" ? "computer" : "server"} />
                  {side === "local" ? "Este equipo" : "Servidor"}
                </button>
              ))}
            </div>
          )}
          <main
            className={`panes${narrow ? ` single show-${shown}` : ""}`}
            style={{ "--site": siteColor(server.color) } as CSSProperties}
          >
            {pane("local")}
            <div className="channel">
              {(!narrow || shown === "local") && sendButton("local")}
              {(!narrow || shown === "remote") && sendButton("remote")}
              <button
                type="button"
                className="compare"
                title="Resaltar en qué se diferencian las dos carpetas abiertas"
                aria-pressed={comparing}
                onClick={() => {
                  setComparing(!comparing);
                  setOnlyDifferent(false);
                }}
              >
                <Icon name="compare" />
                Comparar
              </button>
              {idea(40) && (
                <button
                  type="button"
                  className="compare parallel"
                  title="Al entrar en una carpeta, el otro panel abre la equivalente"
                  aria-pressed={linked !== null}
                  onClick={() => setLinked(linked ? null : { local: panes.local.path, remote: panes.remote.path })}
                >
                  <Icon name="link" />
                  En paralelo
                </button>
              )}
            </div>
            {pane("remote")}
          </main>
        </>
      ) : (
        <StartPage
          visible={visible}
          connecting={connecting}
          error={connectError}
          onSite={(site) => void connectSite(site)}
          onConnect={(params) => void connect(params)}
        />
      )}

      {dialog?.type === "trust" && (
        <TrustDialog
          info={dialog.info}
          onReject={close}
          onAccept={() => {
            close();
            dialog.retry(dialog.info.fingerprint);
          }}
        />
      )}
      {dialog?.type === "password" && (
        <PasswordDialog
          site={dialog.site.name}
          usesKey={dialog.site.keyFile !== null}
          error={dialog.error}
          onClose={close}
          onSubmit={(password, remember) => {
            close();
            void connectSite(dialog.site, password, remember);
          }}
        />
      )}
      {dialog?.type === "conflict" && (
        <ConflictDialog prepared={dialog.prepared} onAnswer={dialog.answer} />
      )}
      {dialog?.type === "folder" && (
        <NameDialog
          title="Nueva carpeta"
          action="Crear carpeta"
          onClose={close}
          onSubmit={(name) => createFolder(dialog.side, name)}
        />
      )}
      {dialog?.type === "rename" && (
        <NameDialog
          title="Cambiar nombre"
          action="Cambiar nombre"
          initial={dialog.name}
          onClose={close}
          onSubmit={(name) => rename(dialog.side, dialog.name, name)}
        />
      )}
      {dialog?.type === "delete" && (
        <ConfirmDialog
          title={
            dialog.names.length === 1
              ? `¿Borrar ${dialog.names[0]}?`
              : `¿Borrar ${dialog.names.length} elementos?`
          }
          action={dialog.side === "local" ? "Mandar a la papelera" : "Borrar del servidor"}
          danger
          onClose={close}
          onConfirm={() => remove(dialog.side, dialog.names)}
        >
          {dialog.names.length > 1 && <NameList names={dialog.names} />}
          <p>
            {dialog.side === "local"
              ? "Podrás recuperarlo desde la papelera de Windows."
              : "Se borra también el contenido de las carpetas. En el servidor no hay papelera: no se puede deshacer."}
          </p>
        </ConfirmDialog>
      )}
      {dialog?.type === "permissions" && (
        <PermissionsDialog
          names={dialog.names}
          initial={parsePermissions(
            panes.remote.entries.find((e) => e.name === dialog.names[0])?.permissions ?? null,
          )}
          hasFolders={panes.remote.entries.some((e) => e.kind === "dir" && dialog.names.includes(e.name))}
          onClose={close}
          onSubmit={(mode, scope) => changePermissions(dialog.names, mode, scope)}
        />
      )}
      {dialog?.type === "problems" && (
        <ProblemsDialog title={dialog.title} problems={dialog.problems} onClose={close} />
      )}
      {dialog?.type === "sync" && (
        <SyncDialog
          tab={tab}
          localDir={panes.local.path}
          remoteDir={panes.remote.path}
          readOnly={!canUpload}
          onSchedule={
            siteId
              ? (mode) => {
                  close();
                  const [localDir, remoteDir] = [panes.local.path, panes.remote.path];
                  onSchedule({ site: siteId, mode, localDir, remoteDir });
                }
              : undefined
          }
          onClose={close}
        />
      )}
      {dialog?.type === "search" && (
        <SearchDialog
          tab={tab}
          side={dialog.side}
          dir={panes[dialog.side].path}
          canSend={dialog.side === "local" ? canUpload : server !== null}
          onShow={(dir, name) => {
            const { side } = dialog;
            close();
            void goTo(side, dir).then(() => show(side, name));
          }}
          onSend={(sourceDir, name) => {
            const { side } = dialog;
            close();
            const direction: Direction = side === "local" ? "upload" : "download";
            const targetDir = panes[other(side)].path;
            void transfer({ direction, sourceDir, names: [name], targetDir });
          }}
          onClose={close}
        />
      )}
      {dialog?.type === "preview" && (
        <PreviewDialog
          tab={tab}
          side={dialog.side}
          dir={panes[dialog.side].path}
          name={dialog.name}
          onClose={close}
        />
      )}
      {dialog?.type === "properties" && <PropertiesDialog tab={tab} {...dialog} onClose={close} />}
      {dialog?.type === "compress" && (
        <NameDialog
          title="Comprimir en ZIP"
          action="Comprimir"
          initial={`${dialog.names.length === 1 ? dialog.names[0]!.replace(/(.)\.[^.]*$/, "$1") : "Archivos"}.zip`}
          keepName
          onClose={close}
          onSubmit={(name) => compress(dialog.names, name)}
        />
      )}
    </div>
  );
}
