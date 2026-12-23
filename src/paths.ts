import type { Side } from "./api";

export type { Side };

export const other = (side: Side): Side => (side === "local" ? "remote" : "local");

export function childPath(dir: string, name: string): string {
  // Las rutas del servidor empiezan por «/»; las de Windows, por su unidad o por «\\».
  const separator = dir.startsWith("/") ? "/" : "\\";
  return dir.endsWith(separator) ? dir + name : dir + separator + name;
}

export const remoteParent = (path: string) => path.replace(/\/+[^/]*\/*$/, "") || "/";

/** Ruta con la que comparar: Windows no distingue mayúsculas y los servidores, normalmente, sí. */
export const plainPath = (side: Side, path: string) => (side === "local" ? path.toLowerCase() : path);

/** `path` es `base` o está dentro. */
export function isInside(side: Side, path: string, base: string): boolean {
  const separator = base.startsWith("/") ? "/" : "\\";
  const [p, b] = [plainPath(side, path), plainPath(side, base)];
  return p === b || p.startsWith(b.endsWith(separator) ? b : b + separator);
}
