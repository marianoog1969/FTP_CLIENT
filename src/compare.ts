import type { Entry, Listing, Side } from "./api";

/** En qué se diferencia un elemento del que tiene el mismo nombre en el otro panel. */
export type Mark = "only" | "newer" | "older" | "different";
export type Marks = ReadonlyMap<string, Mark>;

export const MARKS: Record<Mark, string> = {
  only: "solo aquí",
  newer: "más reciente",
  older: "más antiguo",
  different: "distinto",
};

/** Lo mismo en un solo signo, para no quitarle sitio al nombre. */
export const MARK_SIGNS: Record<Mark, string> = { only: "+", newer: "↑", older: "↓", different: "≠" };

/** SFTP y FTP redondean las fechas a segundos. */
const SAME_TIME = 2000;

/** Compara lo que se ve en los dos paneles, sin entrar en las subcarpetas. */
export function compare(local: Listing, remote: Listing): Record<Side, Marks> {
  const dates = local.exactTimes && remote.exactTimes;
  const byName = (entries: Entry[]) => new Map(entries.map((e) => [e.name.toLowerCase(), e]));
  const others = { local: byName(remote.entries), remote: byName(local.entries) };
  const mark = (entry: Entry, other: Entry | undefined): Mark | null => {
    if (!other) return "only";
    if ((entry.kind === "dir") !== (other.kind === "dir")) return "different";
    if (entry.kind === "dir") return null;
    const age =
      dates && entry.modified !== null && other.modified !== null ? entry.modified - other.modified : 0;
    if (Math.abs(age) > SAME_TIME) return age > 0 ? "newer" : "older";
    return entry.size === other.size ? null : "different";
  };
  const marks = (entries: Entry[], others: Map<string, Entry>) => {
    const found = new Map<string, Mark>();
    for (const entry of entries) {
      const how = mark(entry, others.get(entry.name.toLowerCase()));
      if (how) found.set(entry.name, how);
    }
    return found;
  };
  return { local: marks(local.entries, others.local), remote: marks(remote.entries, others.remote) };
}
