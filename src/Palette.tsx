import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "./Icon";

export interface Command {
  group: "Sitios" | "Carpetas" | "Acciones";
  icon: IconName;
  label: string;
  detail?: string;
  keys?: string;
  run: () => void;
}

/** De cada grupo, para que se vean los tres. */
const MAX = 4;
const GROUPS: Command["group"][] = ["Sitios", "Carpetas", "Acciones"];
const plain = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

/** Buscador de acciones (Ctrl+K): va a un sitio, a una carpeta o a una orden escribiendo. */
export function Palette({ commands, onClose }: { commands: Command[]; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [text, setText] = useState("");
  const [cursor, setCursor] = useState(0);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);

  const found = useMemo(() => {
    const words = plain(text).split(/\s+/).filter(Boolean);
    const matching = commands.filter((c) => {
      // La ruta de una carpeta no cuenta: todas llevan los nombres de las de arriba.
      const all = plain(c.group === "Carpetas" ? c.label : `${c.label} ${c.detail ?? ""}`);
      return words.every((w) => all.includes(w));
    });
    return GROUPS.flatMap((g) => matching.filter((c) => c.group === g).slice(0, MAX));
  }, [commands, text]);

  const run = (command: Command | undefined) => {
    if (!command) return;
    onClose();
    command.run();
  };
  const keyDown = (event: KeyboardEvent) => {
    if (event.key === "ArrowDown") setCursor(Math.min(found.length - 1, cursor + 1));
    else if (event.key === "ArrowUp") setCursor(Math.max(0, cursor - 1));
    else if (event.key === "Enter") run(found[cursor]);
    else return;
    event.preventDefault();
  };

  return createPortal(
    <dialog
      ref={ref}
      className="palette"
      aria-label="Buscador de acciones"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={keyDown}
    >
      <label className="palette-input">
        <Icon name="search" />
        <input
          autoFocus
          spellCheck={false}
          aria-label="Qué quieres hacer"
          placeholder="Escribe un sitio, una carpeta o una acción"
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setCursor(0);
          }}
        />
        <kbd>Esc</kbd>
      </label>
      <div className="palette-list" role="listbox">
        {found.map((c, i) => (
          <div key={`${c.group}${c.label}${c.detail}`}>
            {found[i - 1]?.group !== c.group && <h3>{c.group}</h3>}
            <button
              type="button"
              role="option"
              aria-selected={i === cursor}
              onPointerMove={() => setCursor(i)}
              onClick={() => run(c)}
            >
              <Icon name={c.icon} />
              <span>{c.label}</span>
              {c.detail && <small>{c.detail}</small>}
              {c.keys && <kbd>{c.keys}</kbd>}
            </button>
          </div>
        ))}
        {found.length === 0 && <p className="hint">No hay nada con ese nombre.</p>}
      </div>
    </dialog>,
    document.body,
  );
}
