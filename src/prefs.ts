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

/** Colores para los botones y para el lado del servidor. El ámbar no está: es el de este equipo. */
export const ACCENTS = [
  { key: "blue", label: "Azul" },
  { key: "teal", label: "Turquesa" },
  { key: "green", label: "Verde" },
  { key: "purple", label: "Morado" },
  { key: "graphite", label: "Grafito" },
] as const;

export interface Prefs {
  theme: "system" | "light" | "dark";
  accent: (typeof ACCENTS)[number]["key"];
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
  accent: "blue",
  zoom: 100,
  density: "normal",
  nativeIcons: true,
  columns: {
    local: [
      column("size", 82),
      column("modified", 96),
      column("type", 150, false),
      column("permissions", 130, false),
    ],
    remote: [
      column("size", 82),
      column("modified", 96),
      column("type", 150, false),
      column("permissions", 88),
    ],
  },
  tree: TREE_WIDTH,
};

/** Anchos de serie hasta la 0.4.0. Quien no los cambió pasa a los de ahora. */
const OLD_WIDTHS: Partial<Record<ColumnKey, number>> = { size: 76, modified: 114, permissions: 78 };

const KEY = "preferencias";

function read(): Prefs {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<Prefs>;
    const columns = (side: Side) =>
      DEFAULTS.columns[side].map((c) => {
        const before = saved.columns?.[side]?.find((s) => s.key === c.key);
        if (!before) return c;
        return { ...before, width: before.width === OLD_WIDTHS[c.key] ? c.width : before.width };
      });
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
  if (
    before.theme !== current.theme ||
    before.accent !== current.accent ||
    before.zoom !== current.zoom
  )
    applyLook();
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

/** Tema, color y tamaño. Hay que llamarla también al abrir el programa. */
export function applyLook() {
  const { theme, accent, zoom } = current;
  document.documentElement.dataset.accent = accent;
  document.documentElement.style.colorScheme = theme === "system" ? "light dark" : theme;
  void getCurrentWindow().setTheme(theme === "system" ? null : theme);
  void getCurrentWebview().setZoom(zoom / 100);
}
