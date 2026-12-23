/** Colores con los que se distingue un sitio de otro. */
export const SITE_COLORS: { key: string; label: string }[] = [
  { key: "red", label: "Rojo" },
  { key: "orange", label: "Naranja" },
  { key: "green", label: "Verde" },
  { key: "teal", label: "Turquesa" },
  { key: "purple", label: "Morado" },
  { key: "gray", label: "Gris" },
];

export const siteColor = (key: string | null | undefined): string | undefined =>
  SITE_COLORS.some((c) => c.key === key) ? `var(--site-${key})` : undefined;
