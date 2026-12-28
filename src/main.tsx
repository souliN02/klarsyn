import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { Pane } from "./features/browse/pane";
import * as api from "./lib/api";
import { Choices } from "./lib/settings";
import { followWindowsTheme } from "./lib/theme";
import "./index.css";

followWindowsTheme();

// Here and not in the app, so it stays the same one when Vite loads changed code into the window
const choices = new Choices(api);
const pane = new Pane(api, choices.arrangement);

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App pane={pane} choices={choices} />
    </StrictMode>,
  );
}
