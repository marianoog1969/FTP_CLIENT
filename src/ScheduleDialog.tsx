import { open } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState, type FormEvent } from "react";
import { api, errorText, type Schedule, type Site, type SyncMode, type Task } from "./api";
import { Modal } from "./Dialogs";
import { when } from "./format";
import { SYNC_MODES } from "./SyncDialog";

const DAYS = ["L", "M", "X", "J", "V", "S", "D"];
const DAY_NAMES = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];

export const newSchedule = (patch: Partial<Task> = {}): Task => ({
  id: "",
  name: "",
  site: "",
  localDir: "",
  remoteDir: "",
  mode: "upload",
  deleteExtra: false,
  when: { kind: "daily", time: "20:00", days: [1, 2, 3, 4, 5] },
  enabled: true,
  ...patch,
});

function describe({ when }: Task): string {
  if (when.kind === "every") {
    const { minutes } = when;
    if (minutes % 60 !== 0) return `Cada ${minutes} minutos`;
    return minutes === 60 ? "Cada hora" : `Cada ${minutes / 60} horas`;
  }
  const { time, days } = when;
  const which =
    days.length === 7
      ? "Todos los días"
      : days.join() === "1,2,3,4,5"
        ? "De lunes a viernes"
        : days.map((d) => DAY_NAMES[d - 1]).join(", ");
  return `${which[0]?.toUpperCase()}${which.slice(1)} a las ${time}`;
}

interface Props {
  /** Tarea a medio escribir, si se viene de la ventana de sincronizar. */
  draft: Task | null;
  onClose: () => void;
}

export function ScheduleDialog({ draft, onClose }: Props) {
  const [schedule, setSchedule] = useState<Schedule | null>(null);
  const tasks = schedule?.tasks;
  const [sites, setSites] = useState<Site[]>([]);
  const [editing, setEditing] = useState<Task | null>(draft);
  const [removing, setRemoving] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void api.listSchedule().then(setSchedule);
    void api.listSites().then(setSites);
    const stop = listen<Schedule>("schedule", ({ payload }) => setSchedule(payload));
    return () => void stop.then((f) => f());
  }, []);

  const attempt = async (action: () => Promise<void>) => {
    setError(null);
    try {
      await action();
      setSchedule(await api.listSchedule());
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    }
  };

  const siteName = (id: string) => sites.find((s) => s.id === id)?.name ?? "Sitio borrado";
  const problem = error && (
    <p className="notice error" role="alert">
      {error}
    </p>
  );

  if (editing) {
    return (
      <TaskForm
        initial={editing}
        sites={sites}
        problem={problem}
        onCancel={() => {
          setError(null);
          setEditing(null);
        }}
        onSave={async (task) => {
          if (await attempt(() => api.saveSchedule(task))) setEditing(null);
        }}
      />
    );
  }
  return (
    <Modal title="Sincronizaciones programadas" wide onClose={onClose}>
      <label className="check">
        <input
          type="checkbox"
          disabled={!schedule}
          checked={schedule?.background ?? true}
          onChange={(e) => {
            const on = e.target.checked;
            void attempt(() => api.setBackground(on));
          }}
        />
        Hacerlas también con el programa cerrado
      </label>
      <p className="hint">
        {schedule?.background === false
          ? "Solo se hacen con el programa abierto. Si a su hora estaba cerrado, se hacen al abrirlo."
          : "Windows las hace a su hora, sin abrir ninguna ventana. El equipo tiene que estar encendido y con tu sesión iniciada, aunque esté bloqueada."}
      </p>
      {schedule?.background && schedule.problem && (
        <p className="notice warn" role="alert">
          Con el programa cerrado no se van a hacer. {schedule.problem}
        </p>
      )}
      {schedule?.elsewhere && (
        <p className="notice warn">
          Otra copia del programa, quizá sin ventana, está haciendo las sincronizaciones. Aquí verás el
          resultado cuando termine.
        </p>
      )}
      <div className="tasks">
        {tasks?.length === 0 && <p>Todavía no hay ninguna.</p>}
        {tasks?.map((task) => (
          <article key={task.id} className={task.enabled ? undefined : "off"}>
            <label className="check">
              <input
                type="checkbox"
                aria-label={`Activar ${task.name}`}
                checked={task.enabled}
                onChange={(e) => {
                  const enabled = e.target.checked;
                  void attempt(() => api.saveSchedule({ ...task, enabled }));
                }}
              />
            </label>
            <div>
              <strong>{task.name}</strong>
              <span>
                {SYNC_MODES[task.mode].label}, {siteName(task.site)}. {describe(task)}.
              </span>
              <span className={task.last && !task.last.ok ? "bad" : undefined}>
                {task.running
                  ? "En marcha…"
                  : task.last
                    ? `${when(task.last.time)}: ${task.last.text}`
                    : "No se ha hecho nunca."}
              </span>
              {task.enabled && task.next && !task.running && <span>Próxima: {when(task.next)}</span>}
            </div>
            {removing === task.id ? (
              <button
                type="button"
                className="danger"
                onClick={() => void attempt(() => api.deleteSchedule(task.id))}
              >
                Quitarla
              </button>
            ) : (
              <>
                <button
                  type="button"
                  disabled={task.running || schedule?.elsewhere}
                  onClick={() => void attempt(() => api.runSchedule(task.id))}
                >
                  Hacer ahora
                </button>
                <button type="button" onClick={() => setEditing(task)}>
                  Cambiar…
                </button>
                <button type="button" onClick={() => setRemoving(task.id)}>
                  Quitar…
                </button>
              </>
            )}
          </article>
        ))}
      </div>
      {sites.length === 0 && tasks && (
        <p className="notice warn">Para programar una sincronización hace falta un sitio guardado.</p>
      )}
      {problem}
      <div className="actions">
        <button type="button" onClick={onClose}>
          Cerrar
        </button>
        <button
          type="button"
          className="primary"
          disabled={sites.length === 0}
          onClick={() => {
            const [site] = sites;
            setEditing(
              newSchedule({
                site: site!.id,
                localDir: site!.localDir ?? "",
                remoteDir: site!.remoteDir ?? "",
                mode: site!.readOnly ? "download" : "upload",
              }),
            );
          }}
        >
          Nueva…
        </button>
      </div>
    </Modal>
  );
}

const STEPS = ["Carpetas", "Qué hacer", "Cuándo", "Resumen"];

interface FormProps {
  initial: Task;
  sites: Site[];
  problem: React.ReactNode;
  onSave: (task: Task) => Promise<void>;
  onCancel: () => void;
}

function TaskForm({ initial, sites, problem, onSave, onCancel }: FormProps) {
  const [task, setTask] = useState(initial);
  const last = STEPS.length - 1;
  // Una que ya existe se abre por el resumen, y desde ahí se va a lo que se quiera cambiar.
  const [step, setStep] = useState(task.id ? last : 0);
  const set = (patch: Partial<Task>) => setTask((t) => ({ ...t, ...patch }));
  const site = sites.find((s) => s.id === task.site);
  const { when } = task;
  const name = task.name.trim() || site?.name || "";

  const pickFolder = async () => {
    const path = await open({ title: "Elige la carpeta de este equipo", multiple: false, directory: true });
    if (path) set({ localDir: path });
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (step < last) return setStep(step + 1);
    void onSave({ ...task, name });
  };

  return (
    <Modal title={task.id ? "Cambiar la sincronización" : "Programar una sincronización"} onClose={onCancel}>
      <form className="form" onSubmit={submit}>
        <ol className="steps">
          {STEPS.map((label, i) => (
            <li
              key={label}
              aria-current={i === step ? "step" : undefined}
              className={i < step ? "past" : undefined}
            >
              <button type="button" disabled={i >= step} onClick={() => setStep(i)}>
                <b>{i + 1}</b>
                {label}
              </button>
            </li>
          ))}
        </ol>
        {step === 3 && (
          <>
            <Summary task={task} site={site} />
            <label>
              Nombre
              <input
                autoFocus
                placeholder={site?.name}
                value={task.name}
                onChange={(e) => set({ name: e.target.value })}
              />
            </label>
          </>
        )}
        {step === 0 && (
          <>
            <label>
              Sitio
              <select
                required
                value={task.site}
                onChange={(e) => {
                  const next = sites.find((s) => s.id === e.target.value);
                  set({ site: e.target.value, ...(next?.readOnly && { mode: "download" }) });
                }}
              >
                {!site && <option value="">Elige un sitio</option>}
                {sites.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </select>
            </label>
            {site && !site.hasPassword && !site.keyFile && (
              <p className="notice warn">
                Este sitio no tiene la contraseña guardada. Sin ella no se puede conectar solo.
              </p>
            )}
            <div className="fields">
              <label className="grow">
                Carpeta de este equipo
                <input
                  required
                  spellCheck={false}
                  value={task.localDir}
                  onChange={(e) => set({ localDir: e.target.value })}
                />
              </label>
              <button type="button" onClick={() => void pickFolder()}>
                Elegir…
              </button>
            </div>
            <label>
              Carpeta del servidor
              <input
                required
                spellCheck={false}
                pattern="/.*"
                title="Empieza por /"
                placeholder="/"
                value={task.remoteDir}
                onChange={(e) => set({ remoteDir: e.target.value })}
              />
            </label>
          </>
        )}
        {step === 1 && (
          <>
            <fieldset className="choices">
              {(Object.keys(SYNC_MODES) as SyncMode[]).map((mode) => (
                <label key={mode} className="check">
                  <input
                    type="radio"
                    name="mode"
                    checked={task.mode === mode}
                    disabled={site?.readOnly && mode !== "download"}
                    onChange={() => set({ mode })}
                  />
                  <span>
                    <strong>{SYNC_MODES[mode].label}</strong>
                    {SYNC_MODES[mode].detail}
                  </span>
                </label>
              ))}
            </fieldset>
            {task.mode !== "both" && (
              <label className="check">
                <input
                  type="checkbox"
                  checked={task.deleteExtra}
                  onChange={(e) => set({ deleteExtra: e.target.checked })}
                />
                {task.mode === "upload"
                  ? "Borrar del servidor lo que ya no esté en este equipo. No se puede deshacer."
                  : "Mandar a la papelera lo que ya no esté en el servidor."}
              </label>
            )}
          </>
        )}
        {step === 2 && (
          <>
            <label>
              Cuándo
              <select
                value={when.kind}
                onChange={(e) =>
                  set({
                    when:
                      e.target.value === "every"
                        ? { kind: "every", minutes: 60 }
                        : { kind: "daily", time: "20:00", days: [1, 2, 3, 4, 5] },
                  })
                }
              >
                <option value="daily">A una hora</option>
                <option value="every">Cada cierto tiempo</option>
              </select>
            </label>
            {when.kind === "every" ? (
              <label>
                Cada
                <span className="unit">
                  <input
                    required
                    type="number"
                    min={5}
                    max={10080}
                    value={when.minutes || ""}
                    onChange={(e) => set({ when: { ...when, minutes: Number(e.target.value) } })}
                  />
                  minutos
                </span>
              </label>
            ) : (
              <div className="fields">
                <label>
                  Hora
                  <input
                    required
                    type="time"
                    value={when.time}
                    onChange={(e) => set({ when: { ...when, time: e.target.value } })}
                  />
                </label>
                <div className="days" role="group" aria-label="Días">
                  {DAYS.map((label, i) => {
                    const day = i + 1;
                    const on = when.days.includes(day);
                    return (
                      <button
                        key={day}
                        type="button"
                        aria-label={DAY_NAMES[i]}
                        aria-pressed={on}
                        onClick={() => {
                          const days = on ? when.days.filter((d) => d !== day) : [...when.days, day].sort();
                          set({ when: { ...when, days } });
                        }}
                      >
                        {label}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </>
        )}
        <p className="hint" hidden={step !== 1}>
          Nunca reemplaza un archivo del destino que sea más reciente: esos quedan para hacerlos a mano.
        </p>
        {problem}
        <div className="actions">
          {step > 0 && (
            <button type="button" className="first" onClick={() => setStep(step - 1)}>
              Atrás
            </button>
          )}
          <button type="button" onClick={onCancel}>
            Cancelar
          </button>
          <button
            type="submit"
            className="primary"
            disabled={when.kind === "daily" && when.days.length === 0}
          >
            {step < last ? "Siguiente" : task.id ? "Guardar" : "Programar"}
          </button>
        </div>
      </form>
    </Modal>
  );
}

/** Lo que va a pasar, dicho entero antes de guardarlo. */
function Summary({ task, site }: { task: Task; site: Site | undefined }) {
  const deletes = task.deleteExtra && task.mode !== "both";
  const up = task.mode === "upload";
  const what = {
    upload: "Subirá al servidor lo que sea nuevo o haya cambiado en este equipo.",
    download: "Bajará a este equipo lo que sea nuevo o haya cambiado en el servidor.",
    both: "Copiará en los dos sentidos lo que sea nuevo o haya cambiado.",
  }[task.mode];
  return (
    <dl className="summary">
      <dt>Cuándo</dt>
      <dd>{describe(task)}</dd>
      <dt>{up || task.mode === "both" ? "Desde" : "Hacia"}</dt>
      <dd>Este equipo, {task.localDir}</dd>
      <dt>{up ? "Hacia" : task.mode === "both" ? "Y desde" : "Desde"}</dt>
      <dd>
        {site?.name}, {task.remoteDir}
      </dd>
      <dt>Qué hará</dt>
      <dd>{what}</dd>
      <dt>Borrar</dt>
      <dd className={deletes && up ? "bad" : undefined}>
        {!deletes
          ? "No borrará nada."
          : up
            ? "Borrará del servidor lo que ya no esté en este equipo. No se puede deshacer."
            : "Mandará a la papelera lo que ya no esté en el servidor."}
      </dd>
    </dl>
  );
}
