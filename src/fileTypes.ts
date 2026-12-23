// Icono y nombre que da Windows a cada tipo de archivo. Se piden una vez por extensión.
import { useEffect, useSyncExternalStore } from "react";
import { api, type Entry, type FileType } from "./api";

/** Las carpetas llevan esta clave, que no puede ser una extensión. */
const FOLDER = "/";
const known = new Map<string, FileType>();
const asked = new Set<string>();
const listeners = new Set<() => void>();
let version = 0;

export const keyOf = (entry: Entry): string => {
  if (entry.kind !== "file") return FOLDER;
  const dot = entry.name.lastIndexOf(".");
  return dot < 0 ? "" : entry.name.slice(dot + 1).toLowerCase();
};

async function ask(keys: string[]) {
  keys.forEach((k) => asked.add(k));
  // De pocas en pocas, para que las primeras se vean pronto.
  for (let i = 0; i < keys.length; i += 20) {
    const some = keys.slice(i, i + 20);
    const types = await api.fileTypes(some.map((k) => (k === FOLDER ? null : k))).catch(() => []);
    types.forEach((type, j) => known.set(some[j]!, type));
    version++;
    listeners.forEach((l) => l());
  }
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

/** Tipos de los archivos de una carpeta. Mientras llegan, no hay ninguno. */
export function useFileTypes(entries: Entry[], wanted: boolean): (entry: Entry) => FileType | undefined {
  useSyncExternalStore(subscribe, () => version);
  useEffect(() => {
    if (!wanted) return;
    const missing = [...new Set(entries.map(keyOf))].filter((k) => !asked.has(k));
    if (missing.length > 0) void ask(missing);
  }, [entries, wanted]);
  return (entry) => known.get(keyOf(entry));
}
