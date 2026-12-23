import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  asError,
  errorText,
  type ConnectParams,
  type Direction,
  type Listing,
  type OnConflict,
  type Prepared,
  type TransferProgress,
  type TransferRequest,
  type Untrusted,
} from "./api";
import { Activity, type Job } from "./Activity";
import { ConnectBar } from "./ConnectBar";
import { ConflictDialog, NewFolderDialog, TrustDialog } from "./Dialogs";
import { FilePane, type Side } from "./FilePane";
import { count } from "./format";

interface PaneState extends Listing {
  loading: boolean;
  error: string | null;
}

type Dialog =
  | { type: "trust"; info: Untrusted; params: ConnectParams }
  | { type: "conflict"; prepared: Prepared; answer: (choice: OnConflict | null) => void }
  | { type: "folder"; side: Side }
  | null;

const EMPTY: PaneState = { path: "", entries: [], loading: false, error: null };

const other = (side: Side): Side => (side === "local" ? "remote" : "local");

const remoteParent = (path: string) => path.replace(/\/+[^/]*\/*$/, "") || "/";

export const childPath = (side: Side, dir: string, name: string) => {
  const separator = side === "local" ? "\\" : "/";
  return dir.endsWith(separator) ? dir + name : dir + separator + name;
};

export function App() {
  const [panes, setPanes] = useState<Record<Side, PaneState>>({ local: EMPTY, remote: EMPTY });
  const [selection, setSelection] = useState<Record<Side, string[]>>({ local: [], remote: [] });
  const [drives, setDrives] = useState<string[]>([]);
  const [server, setServer] = useState<ConnectParams | null>(null);
  const [connecting, setConnecting] = useState(false);
  const [connectError, setConnectError] = useState<string | null>(null);
  const [jobs, setJobs] = useState<Job[]>([]);
  const [log, setLog] = useState<string[]>([]);
  const [dialog, setDialog] = useState<Dialog>(null);

  const panesRef = useRef(panes);
  panesRef.current = panes;
  const connected = useRef(false);
  connected.current = server !== null;
  // Descarta las respuestas que llegan después de haber ido a otra carpeta.
  const visit = useRef({ local: 0, remote: 0 });
  const nextKey = useRef(1);
  const asking = useRef<Promise<unknown>>(Promise.resolve());

  const patchPane = useCallback((side: Side, patch: Partial<PaneState>) => {
    setPanes((p) => ({ ...p, [side]: { ...p[side], ...patch } }));
  }, []);

  const select = useCallback((side: Side, names: string[]) => {
    setSelection((s) => ({ ...s, [side]: names }));
  }, []);

  const addLog = useCallback((line: string) => {
    const time = new Date().toLocaleTimeString("es-ES");
    setLog((lines) => [...lines.slice(-499), `${time}  ${line}`]);
  }, []);

  const load = useCallback(
    async (side: Side, request: () => Promise<Listing>) => {
      const turn = ++visit.current[side];
      patchPane(side, { loading: true, error: null });
      try {
        const listing = await request();
        if (turn !== visit.current[side]) return;
        const moved = listing.path !== panesRef.current[side].path;
        patchPane(side, { ...listing, loading: false });
        if (moved) select(side, []);
        else {
          const names = new Set(listing.entries.map((e) => e.name));
          setSelection((s) => ({ ...s, [side]: s[side].filter((n) => names.has(n)) }));
        }
      } catch (e) {
        if (turn !== visit.current[side]) return;
        patchPane(side, { loading: false, error: errorText(e) });
      }
    },
    [patchPane, select],
  );

  const goTo = useCallback(
    (side: Side, path: string) =>
      load(side, () => (side === "local" ? api.listLocal(path) : api.listRemote(path))),
    [load],
  );

  const goUp = useCallback(
    (side: Side) => {
      const { path } = panesRef.current[side];
      return load(side, () =>
        side === "local" ? api.listLocal(path, true) : api.listRemote(remoteParent(path)),
      );
    },
    [load],
  );

  const refresh = useCallback((side: Side) => goTo(side, panesRef.current[side].path), [goTo]);

  useEffect(() => {
    void api.localStart().then((start) => {
      setDrives(start.drives);
      void goTo("local", start.path);
    });
  }, [goTo]);

  useEffect(() => {
    const stops = [
      listen<string>("log", (e) => addLog(e.payload)),
      listen<TransferProgress>("transfer", ({ payload }) =>
        setJobs((all) =>
          all.map((j) => {
            if (j.id !== payload.id || j.state === "done") return j;
            return { ...j, state: "running", startedAt: j.startedAt ?? Date.now(), progress: payload };
          }),
        ),
      ),
    ];
    return () => stops.forEach((stop) => void stop.then((f) => f()));
  }, [addLog]);

  const connect = useCallback(
    async (params: ConnectParams, accept: string | null = null) => {
      setConnecting(true);
      setConnectError(null);
      try {
        const listing = await api.connect(params, accept);
        visit.current.remote++;
        patchPane("remote", { ...listing, loading: false, error: null });
        select("remote", []);
        // La contraseña ya no hace falta en la interfaz.
        setServer({ ...params, password: "" });
      } catch (e) {
        const error = asError(e);
        if (error.kind === "untrusted") setDialog({ type: "trust", info: error, params });
        else {
          setConnectError(errorText(error));
          addLog(errorText(error));
        }
      } finally {
        setConnecting(false);
      }
    },
    [addLog, patchPane, select],
  );

  const disconnect = useCallback(async () => {
    visit.current.remote++;
    setServer(null);
    patchPane("remote", EMPTY);
    select("remote", []);
    await api.disconnect();
    addLog("Desconectado");
  }, [addLog, patchPane, select]);

  const transfer = useCallback(
    async (request: TransferRequest) => {
      if (!connected.current || request.names.length === 0) return;
      const key = nextKey.current++;
      const label =
        request.names.length === 1
          ? request.names[0]!
          : count(request.names.length, "elemento", "elementos");
      const patch = (change: Partial<Job>) =>
        setJobs((all) => all.map((j) => (j.key === key ? { ...j, ...change } : j)));
      const job: Job = {
        key,
        id: null,
        direction: request.direction,
        label,
        target: request.targetDir,
        state: "preparing",
        startedAt: null,
        progress: null,
        outcome: null,
        error: null,
      };
      setJobs((all) => [job, ...all]);

      try {
        const prepared = await api.prepare(request);
        patch({ id: prepared.id, state: "waiting" });
        let mode: OnConflict | null = "skip";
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
        if (mode === null) {
          await api.cancel(prepared.id);
          setJobs((all) => all.filter((j) => j.key !== key));
          return;
        }
        const outcome = await api.run(prepared.id, mode);
        patch({ state: "done", outcome });
        const side: Side = request.direction === "upload" ? "remote" : "local";
        if (side === "local" || connected.current) void refresh(side);
      } catch (e) {
        patch({ state: "done", error: errorText(e) });
      }
    },
    [refresh],
  );

  const send = useCallback(
    (from: Side, names: string[], folder?: string) => {
      const direction: Direction = from === "local" ? "upload" : "download";
      const to = other(from);
      const target = panesRef.current[to].path;
      return transfer({
        direction,
        sourceDir: panesRef.current[from].path,
        names,
        targetDir: folder ? childPath(to, target, folder) : target,
      });
    },
    [transfer],
  );

  // Archivos arrastrados desde el Explorador de Windows.
  const [dropping, setDropping] = useState(false);
  useEffect(() => {
    const stop = getCurrentWebview().onDragDropEvent(async ({ payload }) => {
      if (payload.type === "leave") return setDropping(false);
      const x = payload.position.x / window.devicePixelRatio;
      const y = payload.position.y / window.devicePixelRatio;
      const target = document.elementFromPoint(x, y);
      const over = target?.closest("[data-pane=remote]") != null && connected.current;
      setDropping(over && payload.type !== "drop");
      if (!over || payload.type !== "drop") return;
      const folder = target?.closest<HTMLElement>("[data-folder]")?.dataset.folder;
      const base = panesRef.current.remote.path;
      const groups = new Map<string, string[]>();
      for (const [dir, name] of await api.splitPaths(payload.paths)) {
        groups.set(dir, [...(groups.get(dir) ?? []), name]);
      }
      for (const [sourceDir, names] of groups) {
        await transfer({
          direction: "upload",
          sourceDir,
          names,
          targetDir: folder ? childPath("remote", base, folder) : base,
        });
      }
    });
    return () => void stop.then((f) => f());
  }, [transfer]);

  const createFolder = async (side: Side, name: string) => {
    const { path } = panes[side];
    await (side === "local" ? api.makeLocalDir(path, name) : api.makeRemoteDir(path, name));
    setDialog(null);
    await refresh(side);
    select(side, [name]);
  };

  const pane = (side: Side) => (
    <FilePane
      side={side}
      {...panes[side]}
      title={side === "local" ? "Este equipo" : (server?.host ?? "Servidor")}
      active={side === "local" || server !== null}
      drives={side === "local" ? drives : []}
      dropping={side === "remote" && dropping}
      selected={selection[side]}
      onSelect={(names) => select(side, names)}
      onGo={(path) => void goTo(side, path)}
      onOpen={(name) => void goTo(side, childPath(side, panes[side].path, name))}
      onUp={() => void goUp(side)}
      onRefresh={() => void refresh(side)}
      onNewFolder={() => setDialog({ type: "folder", side })}
      onSend={(names, folder) => void send(side, names, folder)}
      canSend={server !== null}
    />
  );

  return (
    <div className="app">
      <ConnectBar
        server={server}
        connecting={connecting}
        error={connectError}
        onConnect={(params) => void connect(params)}
        onDisconnect={() => void disconnect()}
      />
      <main className="panes">
        {pane("local")}
        {pane("remote")}
      </main>
      <Activity
        jobs={jobs}
        log={log}
        onCancel={(id) => void api.cancel(id)}
        onClear={() => setJobs((all) => all.filter((j) => j.state !== "done"))}
      />

      {dialog?.type === "trust" && (
        <TrustDialog
          info={dialog.info}
          onReject={() => setDialog(null)}
          onAccept={() => {
            setDialog(null);
            void connect(dialog.params, dialog.info.fingerprint);
          }}
        />
      )}
      {dialog?.type === "conflict" && (
        <ConflictDialog prepared={dialog.prepared} onAnswer={dialog.answer} />
      )}
      {dialog?.type === "folder" && (
        <NewFolderDialog
          onClose={() => setDialog(null)}
          onCreate={(name) => createFolder(dialog.side, name)}
        />
      )}
    </div>
  );
}
