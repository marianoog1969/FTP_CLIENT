import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

export interface MenuItem {
  label: string;
  keys?: string;
  disabled?: boolean;
  danger?: boolean;
  /** Con valor, el elemento se marca o se desmarca. */
  checked?: boolean;
  run: () => void;
}

interface Props {
  x: number;
  y: number;
  /** Los grupos se separan con una línea. */
  groups: MenuItem[][];
  onClose: () => void;
}

export function Menu({ x, y, groups, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState({ left: x, top: y });

  useLayoutEffect(() => {
    const menu = ref.current!;
    const { width, height } = menu.getBoundingClientRect();
    setPlace({
      left: Math.max(4, Math.min(x, window.innerWidth - width - 4)),
      top: Math.max(4, Math.min(y, window.innerHeight - height - 4)),
    });
    const before = document.activeElement as HTMLElement | null;
    menu.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
    return () => before?.focus();
  }, [x, y]);

  useEffect(() => {
    const outside = (e: Event) => {
      if (!ref.current?.contains(e.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);

  const move = (step: number) => {
    const items = [...ref.current!.querySelectorAll<HTMLElement>("button:not(:disabled)")];
    const at = items.indexOf(document.activeElement as HTMLElement);
    items[(at + step + items.length) % items.length]?.focus();
  };

  return createPortal(
    <div
      ref={ref}
      className="menu"
      role="menu"
      style={place}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "ArrowDown") move(1);
        else if (e.key === "ArrowUp") move(-1);
        else if (e.key === "Escape" || e.key === "Tab") onClose();
        else return;
        e.preventDefault();
      }}
    >
      {groups.map((items, i) => (
        <div key={i} role="group">
          {items.map((item) => (
            <button
              key={item.label}
              type="button"
              role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"}
              aria-checked={item.checked}
              className={item.danger ? "risky" : undefined}
              disabled={item.disabled}
              onClick={() => {
                onClose();
                item.run();
              }}
            >
              {item.checked === undefined ? (
                item.label
              ) : (
                <span>
                  <span className="tick">{item.checked && "✓"}</span>
                  {item.label}
                </span>
              )}
              {item.keys && <kbd>{item.keys}</kbd>}
            </button>
          ))}
        </div>
      ))}
    </div>,
    document.body,
  );
}
