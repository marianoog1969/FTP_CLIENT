import { useEffect, useRef, useState } from "react";
import { Icon } from "./Icon";

interface Props {
  path: string;
  disabled: boolean;
  onGo: (path: string) => void;
}

/** Trozos de la ruta con la carpeta a la que lleva cada uno. */
export function crumbs(path: string): { label: string; path: string }[] {
  const separator = path.startsWith("/") ? "/" : "\\";
  // Un recurso de red (\\servidor\recurso) no se puede abrir por partes: es la raíz.
  const root =
    /^\\\\[^\\]+\\[^\\]+\\?/.exec(path)?.[0] ??
    /^[a-z]:\\?/i.exec(path)?.[0] ??
    (separator === "/" ? "/" : "");
  const found = root
    ? [{ label: root.length > 1 ? root.replace(/\\$/, "") : root, path: root }]
    : [];
  let at = root;
  for (const part of path.slice(root.length).split(separator).filter(Boolean)) {
    at = at === "" || at.endsWith(separator) ? at + part : at + separator + part;
    found.push({ label: part, path: at });
  }
  return found;
}

/** Barra de dirección como la del Explorador: se pulsa en cada carpeta, o en el hueco para escribir. */
export function PathBar({ path, disabled, onGo }: Props) {
  const [typed, setTyped] = useState<string | null>(null);
  const strip = useRef<HTMLDivElement>(null);
  const parts = crumbs(path);

  useEffect(() => {
    setTyped(null);
    // Lo que importa de una ruta larga es el final.
    strip.current?.scrollTo({ left: strip.current.scrollWidth });
  }, [path]);

  if (typed !== null) {
    return (
      <form
        className="address"
        onSubmit={(e) => {
          e.preventDefault();
          setTyped(null);
          onGo(typed.trim());
        }}
      >
        <input
          autoFocus
          aria-label="Carpeta"
          spellCheck={false}
          value={typed}
          onFocus={(e) => e.target.select()}
          onChange={(e) => setTyped(e.target.value)}
          onBlur={() => setTyped(null)}
          onKeyDown={(e) => e.key === "Escape" && setTyped(null)}
        />
      </form>
    );
  }
  return (
    <div className="address">
      <div ref={strip} className="crumbs">
        {parts.map((part, i) => (
          <span key={part.path}>
            {i > 0 && <Icon name="chevron" />}
            <button
              type="button"
              aria-current={i === parts.length - 1 ? "location" : undefined}
              onClick={() => onGo(part.path)}
            >
              {part.label}
            </button>
          </span>
        ))}
      </div>
      <button
        type="button"
        className="blank"
        title="Escribir la ruta"
        aria-label="Escribir la ruta"
        disabled={disabled}
        onClick={() => setTyped(path)}
      />
    </div>
  );
}
