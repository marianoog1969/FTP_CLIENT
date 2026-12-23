export type Side = "local" | "remote";

export const other = (side: Side): Side => (side === "local" ? "remote" : "local");

export function childPath(dir: string, name: string): string {
  // Las rutas del servidor empiezan por «/»; las de Windows, por su unidad o por «\\».
  const separator = dir.startsWith("/") ? "/" : "\\";
  return dir.endsWith(separator) ? dir + name : dir + separator + name;
}

export const remoteParent = (path: string) => path.replace(/\/+[^/]*\/*$/, "") || "/";

/** `path` es `base` o está dentro. Windows no distingue mayúsculas. */
export function isInside(path: string, base: string): boolean {
  const separator = base.startsWith("/") ? "/" : "\\";
  const [p, b] = [path.toLowerCase(), base.toLowerCase()];
  return p === b || p.startsWith(b.endsWith(separator) ? b : b + separator);
}
