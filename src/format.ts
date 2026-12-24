const number = new Intl.NumberFormat("es-ES", { maximumFractionDigits: 1 });
const date = new Intl.DateTimeFormat("es-ES", { dateStyle: "short", timeStyle: "short" });

export function bytes(value: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${number.format(value)} ${units[unit]}`;
}

/** Fecha y hora completas. */
export const exactly = (ms: number | null) => (ms === null ? "" : date.format(ms));

const time = new Intl.DateTimeFormat("es-ES", { hour: "2-digit", minute: "2-digit" });
const day = new Intl.DateTimeFormat("es-ES", { day: "numeric", month: "short" });
const dayAndYear = new Intl.DateTimeFormat("es-ES", { day: "numeric", month: "short", year: "numeric" });
const NEAR = new Map([
  [-1, "ayer"],
  [0, "hoy"],
  [1, "mañana"],
]);

/** Fecha como se diría hablando: «hoy, 15:06», «22 dic, 11:15» o, si es de otro año, «14 nov 2025». */
export function when(ms: number | null): string {
  if (ms === null) return "";
  const then = new Date(ms);
  const now = new Date();
  const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  // Redondear salva los días de 23 y 25 horas de los cambios de hora.
  const near = NEAR.get(Math.round((midnight(then) - midnight(now)) / 86_400_000));
  if (!near && then.getFullYear() !== now.getFullYear()) return dayAndYear.format(then);
  return `${near ?? day.format(then)}, ${time.format(then)}`;
}

export const count = (n: number, one: string, many: string) =>
  `${n.toLocaleString("es-ES")} ${n === 1 ? one : many}`;

export function duration(seconds: number): string {
  if (seconds < 60) return `${Math.max(1, Math.round(seconds))} s`;
  if (seconds < 3600) return `${Math.round(seconds / 60)} min`;
  return `${Math.floor(seconds / 3600)} h ${Math.round((seconds % 3600) / 60)} min`;
}
