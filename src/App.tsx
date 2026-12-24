import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { Activity, type ActivityTab, type Draft } from "./Activity";
import { api, canRetry, errorText, isOpen, type Edit, type Job, type Task } from "./api";
import { siteColor } from "./colors";
import { ConfirmDialog, ProblemsDialog } from "./Dialogs";
import { AboutDialog, ManualDialog, UpdateDialog } from "./Help";
import { count } from "./format";
import { Icon } from "./Icon";
import { Menu } from "./Menu";
import { newSchedule, ScheduleDialog } from "./ScheduleDialog";
import { SettingsDialog } from "./SettingsDialog";
import { SETTINGS_CHANGED } from "./StartPage";
import { newVersion } from "./updates";
import { RECONNECT, REMOTE_CHANGED, Workspace, type TabInfo } from "./Workspace";

type Dialog =
  | { type: "overwriteEdit"; edit: Edit }
  | { type: "closeEdit"; edit: Edit }
  | { type: "closeTab"; tab: number; jobs: number }
  | { type: "exit"; jobs: number; edits: number }
  | { type: "problem"; title: string; problems: string[] }
  | { type: "settings" }
  | { type: "schedule"; draft: Task | null }
  | { type: "manual" }
  | { type: "about" }
  | null;

const EDITOR = "editor";
/** «no» si no se quiere saber de versiones nuevas. */
const NOTIFY = "avisar-versiones";
/** Versión de la que no se quiere otro mensaje. Arriba se sigue viendo que existe. */
const SEEN = "version-vista";

export function App() {
  const [tabs, setTabs] = useState<number[]>([1]);
  const [active, setActive] = useState(1);
  const [info, setInfo] = useState<Record<number, TabInfo>>({});
  const [jobs, setJobs] = useState<Job[]>([]);
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const [edits, setEdits] = useState<Edit[]>([]);
  const [log, setLog] = useState<string[]>([]);
  const [editor, setEditor] = useState(() => localStorage.getItem(EDITOR) ?? "");
  const [dialog, setDialog] = useState<Dialog>(null);
  // Ediciones cuyo aviso se ha cerrado; vuelve a salir si se guarda otra vez.
  const [dismissed, setDismissed] = useState<ReadonlySet<number>>(new Set());

  const [notify, setNotify] = useState(() => localStorage.getItem(NOTIFY) !== "no");
  const [update, setUpdate] = useState<string | null>(null);
  const [announcing, setAnnouncing] = useState(false);
  // Pestaña de la actividad que se ha pedido ver desde un aviso.
  const [shown, setShown] = useState<{ tab: ActivityTab } | null>(null);
  const showLog = useCallback(() => setShown({ tab: "log" }), []);
  // Transferencias con fallos cuyo aviso sigue a la vista.
  const [failed, setFailed] = useState<Job[]>([]);
  // Pestañas sin conexión cuyo aviso se ha cerrado; vuelve a salir si se corta otra vez.
  const [quiet, setQuiet] = useState<ReadonlySet<number>>(new Set());
  const [help, setHelp] = useState<{ x: number; y: number } | null>(null);
  const closeHelp = useCallback(() => setHelp(null), []);

  const nextTab = useRef(2);
  const latest = useRef({ tabs, info, jobs, edits, dialog });
  latest.current = { tabs, info, jobs, edits, dialog };

  const addLog = useCallback((tab: number, line: string) => {
    const time = new Date().toLocaleTimeString("es-ES");
    const { tabs, info } = latest.current;
    const host = tabs.length > 1 ? info[tab]?.server?.host : undefined;
    setLog((lines) => [...lines.slice(-499), `${time}  ${host ? `${host}: ` : ""}${line}`]);
  }, []);

  const updateInfo = useCallback((tab: number, next: TabInfo) => {
    setInfo((all) => ({ ...all, [tab]: next }));
    if (next.up) setQuiet((all) => new Set([...all].filter((id) => id !== tab)));
  }, []);

  const updateDraft = useCallback((key: number, draft: Draft | null) => {
    setDrafts((all) => {
      const rest = all.filter((d) => d.key !== key);
      return draft ? [draft, ...rest] : rest;
    });
  }, []);

  useEffect(() => {
    const stops = [
      listen<{ tab: number; line: string }>("log", ({ payload }) => addLog(payload.tab, payload.line)),
      listen<Job>("transfer", ({ payload }) => {
        setJobs((all) =>
          all.some((j) => j.id === payload.id)
            ? all.map((j) => (j.id === payload.id ? payload : j))
            : [payload, ...all],
        );
        if (canRetry(payload)) {
          const reasons = payload.error ? [payload.error] : payload.problems;
          reasons.forEach((text) => addLog(payload.tab, `${payload.label}: ${text}`));
        }
        // Al reintentarla, su aviso deja de valer.
        setFailed((all) => {
          const rest = all.filter((j) => j.id !== payload.id);
          return canRetry(payload) ? [...rest, payload] : rest.length < all.length ? rest : all;
        });
      }),
      listen<Edit[]>("edits", ({ payload }) => {
        setEdits(payload);
        const changed = new Set(payload.filter((e) => e.changed).map((e) => e.id));
        setDismissed((all) => new Set([...all].filter((id) => changed.has(id))));
      }),
    ];
    return () => stops.forEach((stop) => void stop.then((f) => f()));
  }, [addLog]);

  // Lo que quedó sin terminar la última vez.
  useEffect(() => {
    void api.listTransfers().then((saved) =>
      setJobs((all) => [...all, ...saved.reverse().filter((j) => !all.some((o) => o.id === j.id))]),
    );
  }, []);

  useEffect(() => {
    if (!notify) return;
    void api
      .about()
      .then(({ version }) => newVersion(version))
      .then((found) => {
        setUpdate(found);
        setAnnouncing(found !== null && found !== localStorage.getItem(SEEN));
      })
      // Sin internet no hay nada que avisar.
      .catch(() => {});
  }, [notify]);

  // Antes de salir se avisa si queda algo a medias. Lo que está en pausa ya se dejó a propósito.
  useEffect(() => {
    const stop = getCurrentWindow().onCloseRequested((event) => {
      const jobs = latest.current.jobs.filter(
        (j) => j.state === "running" || j.state === "waiting",
      ).length;
      const edits = latest.current.edits.filter((e) => e.changed).length;
      if (jobs + edits === 0) return;
      event.preventDefault();
      setDialog({ type: "exit", jobs, edits });
    });
    return () => void stop.then((f) => f());
  }, []);

  const addTab = useCallback(() => {
    const id = nextTab.current++;
    setTabs((all) => [...all, id]);
    setActive(id);
  }, []);

  const closeTab = useCallback((id: number) => {
    const { tabs } = latest.current;
    const at = tabs.indexOf(id);
    const rest = tabs.filter((t) => t !== id);
    if (rest.length === 0) rest.push(nextTab.current++);
    setTabs(rest);
    setActive((current) => (current === id ? rest[Math.min(at, rest.length - 1)]! : current));
    setInfo(({ [id]: _, ...others }) => others);
    setDialog(null);
  }, []);

  const askCloseTab = useCallback(
    (id: number) => {
      const jobs = latest.current.jobs.filter(
        (j) => j.tab === id && (j.state === "running" || j.state === "waiting"),
      ).length;
      if (jobs > 0) setDialog({ type: "closeTab", tab: id, jobs });
      else closeTab(id);
    },
    [closeTab],
  );

  useEffect(() => {
    const keys = (e: KeyboardEvent) => {
      if (e.key === "F1") {
        e.preventDefault();
        if (!document.querySelector("dialog[open]")) setDialog({ type: "manual" });
        return;
      }
      if (!e.ctrlKey || e.altKey || document.querySelector("dialog[open]")) return;
      const { tabs } = latest.current;
      if (e.key === "t") addTab();
      else if (e.key === "w") askCloseTab(active);
      else if (e.key === "Tab") {
        const at = tabs.indexOf(active);
        setActive(tabs[(at + (e.shiftKey ? -1 : 1) + tabs.length) % tabs.length]!);
      } else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", keys);
    return () => window.removeEventListener("keydown", keys);
  }, [active, addTab, askCloseTab]);

  const schedule = useCallback(
    (draft: Partial<Task>) => setDialog({ type: "schedule", draft: newSchedule(draft) }),
    [],
  );

  const uploadEdit = async (edit: Edit, force = false) => {
    setDialog(null);
    try {
      const result = await api.uploadEdit(edit.id, force);
      if (result === "conflict") setDialog({ type: "overwriteEdit", edit });
      else {
        addLog(edit.tab, `${edit.name}: cambios subidos`);
        window.dispatchEvent(new CustomEvent(REMOTE_CHANGED, { detail: edit.tab }));
      }
    } catch (e) {
      setDialog({ type: "problem", title: `No se ha podido subir ${edit.name}`, problems: [errorText(e)] });
    }
  };

  const resume = async (wanted: Job[]) => {
    const problems = new Set<string>();
    for (const job of wanted) {
      await api.resume(job.tab, job.id).catch((e: unknown) => problems.add(errorText(e)));
    }
    if (problems.size > 0) {
      setDialog({ type: "problem", title: "No se ha podido reanudar", problems: [...problems] });
    }
  };

  const closeEdit = (edit: Edit) => {
    if (edit.changed) setDialog({ type: "closeEdit", edit });
    else void api.closeEdit(edit.id);
  };

  const clearJobs = () => {
    setDrafts((all) => all.filter((d) => d.error === null));
    for (const job of jobs) if (!isOpen(job)) void api.remove(job.id);
    setJobs((all) => all.filter(isOpen));
    setFailed([]);
  };

  const close = () => setDialog(null);
  const notices = edits.filter((e) => e.changed && !dismissed.has(e.id));

  return (
    <div className="app" onContextMenu={(e) => !(e.target instanceof HTMLInputElement) && e.preventDefault()}>
      <nav className="session-tabs" aria-label="Conexiones">
        {tabs.map((id) => {
          const server = info[id]?.server;
          const name = server ? (server.site ?? server.host) : info[id]?.busy ? "Conectando…" : "Nueva conexión";
          return (
            <div
              key={id}
              className={`session-tab${id === active ? " active" : ""}${server?.color ? " colored" : ""}`}
              style={{ "--site": siteColor(server?.color) } as CSSProperties}
            >
              <button
                type="button"
                className="session-name"
                aria-current={id === active ? "page" : undefined}
                onClick={() => setActive(id)}
                onAuxClick={(e) => e.button === 1 && askCloseTab(id)}
              >
                {name}
              </button>
              {(tabs.length > 1 || server) && (
                <button
                  type="button"
                  className="tool"
                  title="Cerrar pestaña (Ctrl+W)"
                  aria-label={`Cerrar ${name}`}
                  onClick={() => askCloseTab(id)}
                >
                  <Icon name="close" />
                </button>
              )}
            </div>
          );
        })}
        <button
          type="button"
          className="tool"
          title="Pestaña nueva (Ctrl+T)"
          aria-label="Pestaña nueva"
          onClick={addTab}
        >
          <Icon name="add" />
        </button>
        <span className="gap" />
        {update && (
          <button type="button" className="new-version" onClick={() => setAnnouncing(true)}>
            <Icon name="downloads" />
            Versión {update} disponible
          </button>
        )}
        <button
          type="button"
          className="tool"
          title="Sincronizaciones programadas"
          aria-label="Sincronizaciones programadas"
          onClick={() => setDialog({ type: "schedule", draft: null })}
        >
          <Icon name="clock" />
        </button>
        <button
          type="button"
          className="tool"
          title="Ajustes"
          aria-label="Ajustes"
          onClick={() => setDialog({ type: "settings" })}
        >
          <Icon name="settings" />
        </button>
        <button
          type="button"
          className="tool"
          title="Ayuda"
          aria-label="Ayuda"
          aria-haspopup="menu"
          onClick={(e) => {
            const box = e.currentTarget.getBoundingClientRect();
            setHelp({ x: box.right - 190, y: box.bottom + 4 });
          }}
        >
          <Icon name="help" />
        </button>
      </nav>
      {help && (
        <Menu
          x={help.x}
          y={help.y}
          groups={[
            [
              { label: "Manual", keys: "F1", run: () => setDialog({ type: "manual" }) },
              { label: "Acerca de", run: () => setDialog({ type: "about" }) },
            ],
          ]}
          onClose={closeHelp}
        />
      )}

      <div className="stage">
        {notices.map((edit) => (
          <div key={edit.id} className="notice bar" role="status">
            <span>
              Has guardado cambios en <strong>{edit.name}</strong> ({edit.host}).
            </span>
            <button
              type="button"
              className="primary"
              disabled={edit.uploading}
              onClick={() => void uploadEdit(edit)}
            >
              {edit.uploading ? "Subiendo…" : "Subir al servidor"}
            </button>
            <button type="button" onClick={() => setDismissed((all) => new Set(all).add(edit.id))}>
              Ahora no
            </button>
          </div>
        ))}
        {tabs.map((id) => {
          const { server, up } = info[id] ?? {};
          if (!server || up || quiet.has(id)) return null;
          return (
            <div key={`corte${id}`} className="notice bar error" role="alert">
              <span>
                Se ha cortado la conexión con <strong>{server.site ?? server.host}</strong>.
              </span>
              <button type="button" onClick={showLog}>
                Ver registro
              </button>
              <button
                type="button"
                onClick={() => window.dispatchEvent(new CustomEvent(RECONNECT, { detail: id }))}
              >
                Volver a conectar
              </button>
              <button
                type="button"
                className="tool"
                aria-label="Cerrar el aviso"
                onClick={() => setQuiet((all) => new Set(all).add(id))}
              >
                <Icon name="close" />
              </button>
            </div>
          );
        })}
        {failed.length > 0 && (
          <div className="notice bar error" role="alert">
            <span>
              {failed.length === 1 ? (
                <>
                  No se ha podido {failed[0]!.direction === "upload" ? "subir" : "bajar"} todo:{" "}
                  <strong>{failed[0]!.label}</strong>. {failed[0]!.error ?? failed[0]!.problems[0]}
                </>
              ) : (
                `${failed.length} transferencias han tenido fallos.`
              )}
            </span>
            <button type="button" onClick={showLog}>
              Ver registro
            </button>
            <button
              type="button"
              onClick={() => {
                setShown({ tab: "jobs" });
                setFailed([]);
              }}
            >
              Ver transferencias
            </button>
            <button type="button" className="tool" aria-label="Cerrar el aviso" onClick={() => setFailed([])}>
              <Icon name="close" />
            </button>
          </div>
        )}
        {tabs.map((id) => (
          <Workspace
            key={id}
            tab={id}
            visible={id === active}
            editor={editor}
            onInfo={updateInfo}
            onLog={addLog}
            onDraft={updateDraft}
            onSchedule={schedule}
            onShowLog={showLog}
          />
        ))}
      </div>

      <Activity
        drafts={drafts}
        jobs={jobs}
        edits={edits}
        log={log}
        editor={editor}
        onEditor={(path) => {
          setEditor(path);
          localStorage.setItem(EDITOR, path);
        }}
        onClear={clearJobs}
        onResume={(wanted) => void resume(wanted)}
        onUploadEdit={(edit) => void uploadEdit(edit)}
        onCloseEdit={closeEdit}
        show={shown}
      />

      {dialog?.type === "overwriteEdit" && (
        <ConfirmDialog
          title={`${dialog.edit.name} ha cambiado en el servidor`}
          action="Reemplazar con mi versión"
          danger
          onClose={close}
          onConfirm={() => void uploadEdit(dialog.edit, true)}
        >
          <p>Alguien lo ha modificado desde que lo abriste. Si subes tu versión, esos cambios se pierden.</p>
        </ConfirmDialog>
      )}
      {dialog?.type === "closeEdit" && (
        <ConfirmDialog
          title={`¿Descartar los cambios de ${dialog.edit.name}?`}
          action="Descartar los cambios"
          danger
          onClose={close}
          onConfirm={() => {
            close();
            void api.closeEdit(dialog.edit.id);
          }}
        >
          <p>Hay cambios guardados que no se han subido. La copia de este equipo se borra.</p>
        </ConfirmDialog>
      )}
      {dialog?.type === "closeTab" && (
        <ConfirmDialog
          title="Hay transferencias en marcha"
          action="Pausarlas y cerrar"
          onClose={close}
          onConfirm={() => closeTab(dialog.tab)}
        >
          <p>
            {count(dialog.jobs, "transferencia se pausará", "transferencias se pausarán")}. Podrás
            reanudarlas desde la lista de abajo.
          </p>
        </ConfirmDialog>
      )}
      {dialog?.type === "exit" && (
        <ConfirmDialog
          title="¿Salir del programa?"
          action="Salir"
          danger={dialog.edits > 0}
          onClose={close}
          onConfirm={() => void getCurrentWindow().destroy()}
        >
          {dialog.jobs > 0 && (
            <p>
              {count(dialog.jobs, "transferencia queda", "transferencias quedan")} sin terminar. Al
              volver a abrir el programa podrás reanudar lo que falte.
            </p>
          )}
          {dialog.edits > 0 && (
            <p>{count(dialog.edits, "archivo editado tiene", "archivos editados tienen")} cambios sin subir.</p>
          )}
        </ConfirmDialog>
      )}
      {dialog?.type === "problem" && (
        <ProblemsDialog title={dialog.title} problems={dialog.problems} onClose={close} />
      )}
      {dialog?.type === "settings" && (
        <SettingsDialog
          notify={notify}
          onNotify={(wanted) => {
            setNotify(wanted);
            localStorage.setItem(NOTIFY, wanted ? "si" : "no");
            if (!wanted) setUpdate(null);
          }}
          onSaved={() => window.dispatchEvent(new Event(SETTINGS_CHANGED))}
          onClose={close}
        />
      )}
      {dialog?.type === "schedule" && <ScheduleDialog draft={dialog.draft} onClose={close} />}
      {update && announcing && (
        <UpdateDialog
          version={update}
          unsaved={edits.some((e) => e.changed)}
          onClose={(silence) => {
            if (silence) localStorage.setItem(SEEN, update);
            setAnnouncing(false);
          }}
        />
      )}
      {dialog?.type === "manual" && <ManualDialog onClose={close} />}
      {dialog?.type === "about" && <AboutDialog onClose={close} />}
    </div>
  );
}
