const plain = (text: string) =>
  text
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLowerCase();

/** Prueba un nombre sin mirar mayúsculas ni acentos. Con * o ? el patrón es el nombre entero. */
export function matcher(filter: string): (name: string) => boolean {
  const wanted = plain(filter.trim());
  if (!/[*?]/.test(wanted)) return (name) => plain(name).includes(wanted);
  const pattern = wanted
    .replace(/[.+^${}()|[\]\\]/g, "\\$&")
    .replace(/\*/g, ".*")
    .replace(/\?/g, ".");
  const whole = new RegExp(`^${pattern}$`, "s");
  return (name) => whole.test(plain(name));
}
