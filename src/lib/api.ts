import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Found } from "./rust/Found";
import type { Item } from "./rust/Item";
import type { Loaded } from "./rust/Loaded";
import type { Settings } from "./rust/Settings";
import type { Status } from "./rust/Status";

/** How many names there are, and how complete that is. Fails with a `Problem`. */
export const status = () => invoke<Status>("status");

/**
 * Finds names. `id` goes up with every search, and there is no answer when a newer one was sent.
 * Fails with a `Problem`.
 */
export const search = (id: number, query: string) => invoke<Found | null>("search", { id, query });

/**
 * More rows of the search with this number, not counting the ones that the app has added. There is
 * no answer when the service no longer has that list. Fails with a `Problem`.
 */
export const rows = (search: number, query: string, start: number, count: number) =>
  invoke<(Item | null)[] | null>("rows", { search, query, start, count });

/** Both of these fail with a `NotOpened`. */
export const open = (path: string) => invoke<void>("open", { path });
export const showInFolder = (path: string) => invoke<void>("show_in_folder", { path });

/** Windows asks for admin rights first. This is done when the service runs. */
export const startService = () => invoke<void>("start_service");

export const loadSettings = () => invoke<Loaded>("load_settings");
export const saveSettings = (settings: Settings) => invoke<void>("save_settings", { settings });

export const showWindow = () => getCurrentWindow().show();
export const minimiseWindow = () => getCurrentWindow().minimize();
export const toggleMaximiseWindow = () => getCurrentWindow().toggleMaximize();
export const closeWindow = () => getCurrentWindow().close();

/** Tells whether the window is maximised, now and after every resize. Returns a function that stops it. */
export function watchMaximised(tell: (maximised: boolean) => void) {
  const appWindow = getCurrentWindow();
  const check = () => appWindow.isMaximized().then(tell);
  check();
  const stop = appWindow.onResized(check);
  return () => {
    stop.then((unlisten) => unlisten());
  };
}
