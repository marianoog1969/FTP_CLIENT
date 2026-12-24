import { useEffect, useState } from "react";
import icon from "../src-tauri/icons/icon.png";
import { api } from "./api";
import { PUBLISHER } from "./Help";

const DURATION = 2000;

/** Bienvenida al abrir el programa. Lo tapa mientras carga y se quita sola, con un clic o con una tecla. */
export function Splash() {
  const [visible, setVisible] = useState(true);
  const [version, setVersion] = useState("");

  useEffect(() => {
    void api.about().then((about) => setVersion(about.version));
    const timer = setTimeout(() => setVisible(false), DURATION);
    return () => clearTimeout(timer);
  }, []);

  useEffect(() => {
    if (!visible) return;
    // La tecla que la quita no debe llegar a lo que hay debajo.
    const skip = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      setVisible(false);
    };
    window.addEventListener("keydown", skip, true);
    return () => window.removeEventListener("keydown", skip, true);
  }, [visible]);

  if (!visible) return null;
  return (
    <div className="splash" onClick={() => setVisible(false)}>
      <img src={icon} alt="" width={112} height={112} />
      <h1>Cliente FTP</h1>
      <p>{PUBLISHER}</p>
      <small>{version && `Versión ${version}`}</small>
    </div>
  );
}
