// Preferencias de aspecto. Son de este equipo y valen para todas las pestañas.
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useSyncExternalStore } from "react";
import type { Side } from "./api";

export type ColumnKey = "size" | "modified" | "type" | "permissions";
export interface Column {
  key: ColumnKey;
  width: number;
  visible: boolean;
}

export interface Prefs {
  theme: "system" | "light" | "dark";
  /** En tanto por ciento. */
  zoom: number;
  density: "compact" | "normal" | "roomy";
  /** Iconos de Windows, o los del programa. */
  nativeIcons: boolean;
  columns: Record<Side, Column[]>;
  /** Ancho del árbol de carpetas. Cero si está oculto. */
  tree: Record<Side, number>;
}

export const ROW_HEIGHT = { compact: 24, normal: 30, roomy: 38 };
export const ZOOMS = [90, 100, 110, 125, 150];
export const TREE_WIDTH: Record<Side, number> = { local: 190, remote: 160 };
export const COLUMN_WIDTH = { min: 50, max: 400 };

const column = (key: ColumnKey, width: number, visible = true): Column => ({ key, width, visible });

export const DEFAULTS: Prefs = {
  theme: "system",
  zoom: 100,
  density: "normal",
  nativeIcons: true,
  columns: {
    local: [
      column("size", 76),
      column("modified", 114),
      column("type", 150, false),
      column("permissions", 130, false),
    ],
    remote: [
      column("size", 76),
      column("modified", 114),
      column("type", 150, false),
      column("permissions", 78),
    ],
  },
  tree: TREE_WIDTH,
};

const KEY = "preferencias";

function read(): Prefs {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<Prefs>;
    const columns = (side: Side) =>
      DEFAULTS.columns[side].map((c) => ({
        ...c,
        ...saved.columns?.[side]?.find((s) => s.key === c.key),
      }));
    return {
      ...DEFAULTS,
      ...saved,
      columns: { local: columns("local"), remote: columns("remote") },
      tree: { ...DEFAULTS.tree, ...saved.tree },
    };
  } catch {
    return DEFAULTS;
  }
}

let current = read();
const listeners = new Set<() => void>();

export function setPrefs(patch: Partial<Prefs>) {
  const before = current;
  current = { ...current, ...patch };
  localStorage.setItem(KEY, JSON.stringify(current));
  if (before.theme !== current.theme || before.zoom !== current.zoom) applyLook();
  listeners.forEach((l) => l());
}

export function setColumn(side: Side, key: ColumnKey, patch: Partial<Column>) {
  const columns = current.columns[side].map((c) => (c.key === key ? { ...c, ...patch } : c));
  setPrefs({ columns: { ...current.columns, [side]: columns } });
}

export const setTree = (side: Side, width: number) =>
  setPrefs({ tree: { ...current.tree, [side]: width } });

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};
export const usePrefs = () => useSyncExternalStore(subscribe, () => current);

/** Tema y tamaño. Hay que llamarla también al abrir el programa. */
export function applyLook() {
  const { theme, zoom } = current;
  document.documentElement.style.colorScheme = theme === "system" ? "light dark" : theme;
  void getCurrentWindow().setTheme(theme === "system" ? null : theme);
  void getCurrentWebview().setZoom(zoom / 100);
}
