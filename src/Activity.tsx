import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useRef, useState } from "react";
import { api, canRetry, isOpen, type Direction, type Edit, type Job } from "./api";
import { History } from "./History";
import { bytes, count, duration } from "./format";
import { Icon } from "./Icon";

/** Transferencia que todavía se está preparando o que no ha llegado a la cola. */
export interface Draft {
  key: number;
  direction: Direction;
  label: string;
  error: string | null;
}

interface Props {
  drafts: Draft[];
  jobs: Job[];
  edits: Edit[];
  log: string[];
  editor: string;
  onEditor: (path: string) => void;
  onClear: () => void;
  onResume: (jobs: Job[]) => void;
  onUploadEdit: (edit: Edit) => void;
  onCloseEdit: (edit: Edit) => void;
  /** Pestaña que se ha pedido desde un aviso. Cada petición es un objeto nuevo. */
  show: { tab: ActivityTab } | null;
}

export type ActivityTab = "jobs" | "edits" | "history" | "log";

export function Activity(props: Props) {
  const { drafts, jobs, edits, log, show } = props;
  const [tab, setTab] = useState<ActivityTab>("jobs");
  const [expanded, setExpanded] = useState(false);
  const end = useRef<HTMLDivElement>(null);
  // Plegado no estorba mientras no hay nada; se abre solo con la primera edición.
  const total = jobs.length + drafts.length + edits.length;
  const before = useRef(0);
  useEffect(() => {
    if (total > before.current && before.current === 0) {
      setTab(edits.length > 0 ? "edits" : "jobs");
      // El progreso de las transferencias ya se ve en la barra.
      if (edits.length > 0) setExpanded(true);
    }
    before.current = total;
  }, [total, edits.length]);
  useEffect(() => {
    if (tab === "log") end.current?.scrollIntoView({ block: "end" });
  }, [tab, log, expanded]);

  useEffect(() => {
    if (!show) return;
    setTab(show.tab);
    setExpanded(true);
  }, [show]);

  const active = jobs.filter((j) => j.state === "running" || j.state === "waiting");
  const paused = jobs.filter((j) => j.state === "paused");
  // Con la lista plegada, cómo ha quedado la última.
  const last = jobs.find((j) => !isOpen(j));
  const finished = jobs.some((j) => !isOpen(j)) || drafts.some((d) => d.error !== null);

  const pickEditor = async () => {
    const path = await open({
      title: "Elige el programa para editar",
      multiple: false,
      directory: false,
      filters: [{ name: "Programas", extensions: ["exe"] }],
    });
    if (path) props.onEditor(path);
  };

  const tabButton = (key: typeof tab, label: string, amount: number) => (
    <button
      type="button"
      aria-pressed={expanded && tab === key}
      onClick={() => {
        setTab(key);
        setExpanded(true);
      }}
    >
      {label}
      {amount > 0 && ` (${amount})`}
    </button>
  );

  return (
    <section className={`activity${expanded ? "" : " folded"}`} aria-label="Actividad">
      <div className="tabs">
        {tabButton("jobs", "Transferencias", active.length + paused.length)}
        {tabButton("edits", "Edición", edits.length)}
        {tabButton("history", "Historial", 0)}
        {tabButton("log", "Registro", 0)}
        {active.length > 0 ? (
          <Overall jobs={active} />
        ) : (
          <span className="gap last">{!expanded && last && `${last.label}: ${status(last)}`}</span>
        )}
        {tab === "jobs" && active.length > 0 && (
          <button type="button" onClick={() => active.forEach((j) => void api.pause(j.id))}>
            Pausar todo
          </button>
        )}
        {tab === "jobs" && paused.length > 0 && (
          <button type="button" onClick={() => props.onResume(paused)}>
            Reanudar todo
          </button>
        )}
        {tab === "jobs" && finished && (
          <button type="button" onClick={props.onClear}>
            Quitar las terminadas
          </button>
        )}
        {expanded && tab === "edits" && (
          <>
            <button
              type="button"
              title={props.editor || "notepad.exe"}
              onClick={() => void pickEditor()}
            >
              Editor: {props.editor.split(/[\\/]/).pop() || "Bloc de notas"}. Cambiar…
            </button>
            {props.editor && (
              <button type="button" onClick={() => props.onEditor("")}>
                Usar el Bloc de notas
              </button>
            )}
          </>
        )}
        <button
          type="button"
          className={`tool fold${expanded ? " open" : ""}`}
          title={expanded ? "Plegar" : "Desplegar"}
          aria-label={expanded ? "Plegar la actividad" : "Desplegar la actividad"}
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          <Icon name="expand" />
        </button>
      </div>
      {expanded && tab === "jobs" && (
        <div className="jobs">
          {jobs.length + drafts.length === 0 && (
            <p className="hint">
              Arrastra archivos de un panel a otro, o suéltalos desde el Explorador de Windows sobre
              el servidor.
            </p>
          )}
          {drafts.map((d) => (
            <article key={`d${d.key}`} className={`job ${d.direction}${d.error ? " failed" : ""}`}>
              <div className="job-line">
                <strong>{d.label}</strong>
                <span className="job-status">{d.error ?? "Preparando…"}</span>
              </div>
              <div className="track" />
            </article>
          ))}
          {jobs.map((job) => (
            <JobRow key={job.id} job={job} onResume={() => props.onResume([job])} />
          ))}
        </div>
      )}
      {expanded && tab === "edits" && (
        <div className="jobs">
          {edits.length === 0 && (
            <p className="hint">
              Elige «Editar» en el menú de un archivo del servidor. Al guardarlo podrás subir los
              cambios.
            </p>
          )}
          {edits.map((edit) => (
            <div key={edit.id} className="edit">
              <strong title={`${edit.host}:${edit.dir}`}>{edit.name}</strong>
              <span className="job-status">
                {edit.uploading
                  ? "Subiendo…"
                  : edit.changed
                    ? "Hay cambios sin subir"
                    : "Sin cambios"}
                {`, ${edit.host}`}
              </span>
              {edit.changed && !edit.uploading && (
                <button type="button" onClick={() => props.onUploadEdit(edit)}>
                  Subir cambios
                </button>
              )}
              <button
                type="button"
                disabled={edit.uploading}
                onClick={() => props.onCloseEdit(edit)}
              >
                Dejar de editar
              </button>
            </div>
          ))}
        </div>
      )}
      {expanded && tab === "history" && <History />}
      {expanded && tab === "log" && (
        <div className="log">
          {log.map((line, i) => (
            <div key={i}>{line}</div>
          ))}
          <div ref={end} />
        </div>
      )}
    </section>
  );
}

/** Progreso de todo lo que está en marcha, a la vista aunque la lista esté plegada. */
function Overall({ jobs }: { jobs: Job[] }) {
  const sum = (of: (p: NonNullable<Job["progress"]>) => number) =>
    jobs.reduce((total, j) => total + (j.progress ? of(j.progress) : 0), 0);
  const [done, total, speed] = [sum((p) => p.bytesDone), sum((p) => p.bytesTotal), sum((p) => p.speed ?? 0)];
  const ratio = total > 0 ? done / total : 0;
  const [first] = jobs;
  const what = jobs.length === 1 ? first!.label : count(jobs.length, "transferencia", "transferencias");
  const details = [
    `${Math.floor(ratio * 100)} %`,
    ...(speed > 0 ? [`${bytes(speed)}/s`, `quedan ${duration((total - done) / speed)}`] : []),
  ];
  return (
    <div className={`overall job ${jobs.every((j) => j.direction === "download") ? "download" : "upload"}`}>
      <Icon name={first!.direction} />
      <strong>{what}</strong>
      <div
        className="track"
        role="progressbar"
        aria-label="Progreso total"
        aria-valuenow={Math.round(ratio * 100)}
      >
        <div style={{ transform: `scaleX(${ratio})` }} />
      </div>
      <span>{details.join(" · ")}</span>
    </div>
  );
}

function JobRow({ job, onResume }: { job: Job; onResume: () => void }) {
  const [open, setOpen] = useState(false);
  const { problems, progress: p } = job;
  const failed =
    job.error !== null || job.failed > 0 || (job.state === "done" && problems.length > 0);
  // Los archivos vacíos no tienen bytes que contar.
  const ratio =
    job.state === "done" && !failed
      ? 1
      : !p
        ? 0
        : p.bytesTotal > 0
          ? p.bytesDone / p.bytesTotal
          : p.filesDone / Math.max(1, p.filesTotal);

  const tool = (icon: "pause" | "play" | "close", title: string, run: () => void) => (
    <button
      type="button"
      className="tool"
      title={title}
      aria-label={`${title}: ${job.label}`}
      onClick={run}
    >
      <Icon name={icon} />
    </button>
  );

  return (
    <article className={`job ${job.direction} ${job.state}${failed ? " failed" : ""}`}>
      <div className="job-line">
        <strong title={`${job.host}, ${job.target}`}>{job.label}</strong>
        <span className="job-status">{status(job)}</span>
        {problems.length > 0 && (
          <button
            type="button"
            className="link"
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            {open ? "Ocultar" : "Ver"} {count(problems.length, "problema", "problemas")}
          </button>
        )}
        {canRetry(job) && (
          <button type="button" className="small" onClick={onResume}>
            Reintentar
          </button>
        )}
        {(job.state === "running" || job.state === "waiting") &&
          tool("pause", "Pausar", () => void api.pause(job.id))}
        {job.state === "paused" && tool("play", "Reanudar", onResume)}
        {(isOpen(job) || job.state === "failed") &&
          tool("close", "Cancelar", () => void api.cancel(job.tab, job.id))}
      </div>
      <div
        className="track"
        role="progressbar"
        aria-label={job.label}
        aria-valuenow={Math.round(ratio * 100)}
      >
        <div style={{ transform: `scaleX(${ratio})` }} />
      </div>
      {open && (
        <ul>
          {problems.map((text, i) => (
            <li key={i}>{text}</li>
          ))}
        </ul>
      )}
    </article>
  );
}

function status(job: Job): string {
  const p = job.progress;
  const upload = job.direction === "upload";
  const size = p ? `${bytes(p.bytesDone)} de ${bytes(p.bytesTotal)}` : "";
  switch (job.state) {
    case "waiting":
      return p ? `En espera, ${size}` : "En espera";
    case "paused":
      // Los de otro día no se ven junto a su pestaña: hace falta decir de qué servidor son.
      return ["En pausa", size, job.tab === 0 && job.host].filter(Boolean).join(", ");
    case "failed":
      return `Detenida: ${job.error ?? ""}`;
    case "cancelled":
    case "done": {
      const parts = [
        count(
          job.copied,
          `archivo ${upload ? "subido" : "bajado"}`,
          `archivos ${upload ? "subidos" : "bajados"}`,
        ),
      ];
      if (job.failed > 0) parts.push(count(job.failed, "fallido", "fallidos"));
      if (job.skipped > 0) parts.push(count(job.skipped, "omitido", "omitidos"));
      return (job.state === "cancelled" ? "Cancelada: " : "") + parts.join(", ");
    }
  }
  if (!p) return upload ? "Subiendo…" : "Bajando…";
  if (p.notice) return p.notice;
  const [first, ...others] = p.current;
  const names = first ? ` ${first}${others.length > 0 ? ` y ${others.length} más` : ""}` : "";
  const parts = [(upload ? "Subiendo" : "Bajando") + names, size];
  if (p.filesTotal > 1)
    parts.push(`${p.filesDone} de ${count(p.filesTotal, "archivo", "archivos")}`);
  if (p.speed) {
    parts.push(`${bytes(p.speed)}/s`, `quedan ${duration((p.bytesTotal - p.bytesDone) / p.speed)}`);
  }
  return parts.join(", ");
}
