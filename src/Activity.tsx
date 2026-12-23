import { useEffect, useRef, useState } from "react";
import type { Direction, Outcome, TransferProgress } from "./api";
import { bytes, count, duration } from "./format";
import { Icon } from "./Icon";

export interface Job {
  key: number;
  id: number | null;
  direction: Direction;
  label: string;
  target: string;
  state: "preparing" | "waiting" | "running" | "done";
  startedAt: number | null;
  progress: TransferProgress | null;
  outcome: Outcome | null;
  error: string | null;
}

interface Props {
  jobs: Job[];
  log: string[];
  onCancel: (id: number) => void;
  onClear: () => void;
}

export function Activity({ jobs, log, onCancel, onClear }: Props) {
  const [tab, setTab] = useState<"jobs" | "log">("jobs");
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (tab === "log") end.current?.scrollIntoView({ block: "end" });
  }, [tab, log]);

  return (
    <section className="activity" aria-label="Actividad">
      <div className="tabs">
        <button type="button" aria-pressed={tab === "jobs"} onClick={() => setTab("jobs")}>
          Transferencias
        </button>
        <button type="button" aria-pressed={tab === "log"} onClick={() => setTab("log")}>
          Registro
        </button>
        {tab === "jobs" && jobs.some((j) => j.state === "done") && (
          <button type="button" className="clear" onClick={onClear}>
            Quitar las terminadas
          </button>
        )}
      </div>
      {tab === "jobs" ? (
        <div className="jobs">
          {jobs.length === 0 && (
            <p className="hint">
              Arrastra archivos de un panel a otro, o suéltalos desde el Explorador de Windows sobre
              el servidor.
            </p>
          )}
          {jobs.map((job) => (
            <JobRow key={job.key} job={job} onCancel={onCancel} />
          ))}
        </div>
      ) : (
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

function JobRow({ job, onCancel }: { job: Job; onCancel: (id: number) => void }) {
  const [open, setOpen] = useState(false);
  const problems = job.outcome?.problems ?? [];
  const failed = job.error !== null || problems.length > 0;
  const finished = job.state === "done" && !failed && !job.outcome?.cancelled;
  const p = job.progress;
  // Los archivos vacíos no tienen bytes que contar.
  const ratio = finished
    ? 1
    : !p
      ? 0
      : p.bytesTotal > 0
        ? p.bytesDone / p.bytesTotal
        : p.filesDone / Math.max(1, p.filesTotal);

  return (
    <article className={`job ${job.direction} ${job.state}${failed ? " failed" : ""}`}>
      <div className="job-line">
        <strong title={job.target}>{job.label}</strong>
        <span className="job-status">{status(job)}</span>
        {problems.length > 0 && (
          <button type="button" className="link" aria-expanded={open} onClick={() => setOpen(!open)}>
            {open ? "Ocultar" : "Ver"} {count(problems.length, "problema", "problemas")}
          </button>
        )}
        {job.state !== "done" && job.id !== null && (
          <button
            type="button"
            className="tool"
            title="Cancelar"
            aria-label={`Cancelar ${job.label}`}
            onClick={() => onCancel(job.id!)}
          >
            <Icon name="close" />
          </button>
        )}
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
  const verb = job.direction === "upload" ? "Subiendo" : "Bajando";
  if (job.error) return job.error;
  if (job.state === "preparing") return "Preparando…";
  if (job.state === "waiting") return "En espera";
  if (job.outcome) {
    const { copied, skipped, cancelled } = job.outcome;
    const done = job.direction === "upload" ? ["subido", "subidos"] : ["bajado", "bajados"];
    const parts = [count(copied, `archivo ${done[0]}`, `archivos ${done[1]}`)];
    if (skipped > 0) parts.push(count(skipped, "omitido", "omitidos"));
    return (cancelled ? "Cancelado: " : "") + parts.join(", ");
  }
  const p = job.progress;
  if (!p) return `${verb}…`;
  const seconds = (Date.now() - (job.startedAt ?? Date.now())) / 1000;
  const speed = seconds > 1 ? p.bytesDone / seconds : 0;
  const parts = [`${verb} ${p.current}`, `${bytes(p.bytesDone)} de ${bytes(p.bytesTotal)}`];
  if (p.filesTotal > 1) parts.push(`${p.filesDone} de ${count(p.filesTotal, "archivo", "archivos")}`);
  if (speed > 0) {
    parts.push(`${bytes(speed)}/s`, `quedan ${duration((p.bytesTotal - p.bytesDone) / speed)}`);
  }
  return parts.join(", ");
}
