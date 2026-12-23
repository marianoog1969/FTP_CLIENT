// Aviso de versiones nuevas. Solo pregunta a GitHub cuál es la última publicada.
const LATEST = "https://api.github.com/repos/marianoog1969/FTP_CLIENT/releases/latest";

/** Compara números de versión, con o sin la «v» delante. */
export function isNewer(candidate: string, current: string): boolean {
  const parts = (version: string) =>
    version
      .replace(/^\D+/, "")
      .split(/[.-]/)
      .map((n) => Number.parseInt(n, 10) || 0);
  const [a, b] = [parts(candidate), parts(current)];
  for (let i = 0; i < 3; i++) {
    const difference = (a[i] ?? 0) - (b[i] ?? 0);
    if (difference !== 0) return difference > 0;
  }
  return false;
}

/** Versión publicada más reciente que la actual, o `null` si no la hay. */
export async function newVersion(current: string): Promise<string | null> {
  const response = await fetch(LATEST, {
    headers: { Accept: "application/vnd.github+json" },
    signal: AbortSignal.timeout(15000),
  });
  // Todavía no se ha publicado ninguna.
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`GitHub ha respondido con el código ${response.status}.`);
  const { tag_name: tag } = (await response.json()) as { tag_name: string };
  return isNewer(tag, current) ? tag.replace(/^v/i, "") : null;
}
