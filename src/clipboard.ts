import type { Side } from "./api";

/** Lo copiado con Ctrl+C en un panel, para pegarlo en el del otro lado. */
export interface Clip {
  tab: number;
  side: Side;
  dir: string;
  names: string[];
}

let clip: Clip | null = null;
export const copyFiles = (next: Clip) => {
  clip = next;
};
export const copiedFiles = () => clip;
