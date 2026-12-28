import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { Search } from "./features/search/search";
import * as api from "./lib/api";
import { followWindowsTheme } from "./lib/theme";
import "./index.css";

followWindowsTheme();

// Here and not in the app, so it stays the same one when Vite loads changed code into the window
const search = new Search(api);

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App search={search} />
    </StrictMode>,
  );
}
