import { useSyncExternalStore } from "react";
import { idea } from "./ideas";

/** Por debajo de este ancho los dos paneles no caben con holgura. */
const query = window.matchMedia("(max-width: 899px)");
const subscribe = (listener: () => void) => {
  query.addEventListener("change", listener);
  return () => query.removeEventListener("change", listener);
};
export const useNarrow = () => useSyncExternalStore(subscribe, () => idea(45) && query.matches);
