import { useEffect, useRef, useState } from "react";
import { canRetry, type Job } from "./api";
import { count } from "./format";
import { Icon } from "./Icon";

const VISIBLE = 6000;

interface Toast {
  job: Job;
  bad: boolean;
}

/** Avisos breves al terminar una transferencia. Los que tienen fallos no se van solos. */
export function Toasts({ jobs, onRetry }: { jobs: Job[]; onRetry: (job: Job) => void }) {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const before = useRef(new Map<number, Job["state"]>());
  const close = (id: number) => setToasts((all) => all.filter((t) => t.job.id !== id));

  useEffect(() => {
    for (const job of jobs) {
      const was = before.current.get(job.id);
      before.current.set(job.id, job.state);
      if (was === undefined || was === job.state) continue;
      if (job.state !== "done" && job.state !== "failed") {
        close(job.id);
        continue;
      }
      const bad = job.state === "failed" || job.failed > 0;
      setToasts((all) => [...all.filter((t) => t.job.id !== job.id), { job, bad }].slice(-3));
      if (!bad) setTimeout(() => close(job.id), VISIBLE);
    }
  }, [jobs]);

  return (
    <div className="toasts" role="status">
      {toasts.map(({ job, bad }) => {
        const up = job.direction === "upload";
        const copied = count(
          job.copied,
          `archivo ${up ? "subido" : "bajado"}`,
          `archivos ${up ? "subidos" : "bajados"}`,
        );
        const reason = job.error ?? job.problems[0];
        return (
          <article key={job.id} className={`toast${bad ? " bad" : ""} ${job.direction}`}>
            <Icon name={bad ? "warning" : "check"} />
            <div>
              <strong>{bad ? `No se ha podido ${up ? "subir" : "bajar"} todo` : copied}</strong>
              <span title={bad ? reason : undefined}>{bad && reason ? reason : `${job.label}, en ${job.host}`}</span>
            </div>
            {bad && canRetry(job) && (
              <button
                type="button"
                onClick={() => {
                  close(job.id);
                  onRetry(job);
                }}
              >
                Reintentar
              </button>
            )}
            <button type="button" className="tool" aria-label="Cerrar el aviso" onClick={() => close(job.id)}>
              <Icon name="close" />
            </button>
          </article>
        );
      })}
    </div>
  );
}
