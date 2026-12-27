import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { followWindowsTheme } from "./lib/theme";
import "./index.css";

followWindowsTheme();

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
