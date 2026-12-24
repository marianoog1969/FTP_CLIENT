import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { applyLook } from "./prefs";
import { Splash } from "./Splash";
import "./styles.css";

applyLook();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
    <Splash />
  </StrictMode>,
);
