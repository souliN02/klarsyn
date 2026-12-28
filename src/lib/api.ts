import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Address } from "./rust/Address";
import type { Arrangement } from "./rust/Arrangement";
import type { Drive } from "./rust/Drive";
import type { Entry } from "./rust/Entry";
import type { Found } from "./rust/Found";
import type { Item } from "./rust/Item";
import type { Loaded } from "./rust/Loaded";
import type { Opened } from "./rust/Opened";
import type { Overview } from "./rust/Overview";
import type { Place } from "./rust/Place";
import type { Settings } from "./rust/Settings";
import type { Status } from "./rust/Status";

/** How many names there are, and how complete that is. Fails with a `Problem`. */
export const status = () => invoke<Status>("status");

/**
 * Finds names, everywhere or only in this folder. `id` goes up with every search, and there is no
 * answer when a newer one was sent. Without the service only the folder is searched.
 */
export const search = (id: number, query: string, folder: string, everywhere: boolean) =>
  invoke<Found | null>("search", { id, query, folder, everywhere });

/**
 * More rows of the search with this number, not counting the ones that the app has added. There is
 * no answer when the service no longer has that list. Fails with a `Problem`.
 */
export const rows = (search: number, query: string, start: number, count: number) =>
  invoke<(Item | null)[] | null>("rows", { search, query, start, count });

/** Opens a file. For a shortcut to a folder, that folder comes back. Fails with a `NotOpened`. */
export const open = (path: string) => invoke<string | null>("open", { path });

/** Makes a list of what is in a folder, and finds the row of `name`. Fails with a `NotOpened`. */
export const openFolder = (folder: string, arrangement: Arrangement, name: string | null) =>
  invoke<Opened>("open_folder", { folder, arrangement, name });
export const closeList = (list: number) => invoke<void>("close_list", { list });

/**
 * What is different since the last time, or nothing. The answer says where these ids are now. Fails
 * with a `NotOpened` when the folder can't be read any more.
 */
export const checkList = (list: number, ids: number[]) =>
  invoke<Overview | null>("check_list", { list, ids });
export const arrangeList = (list: number, arrangement: Arrangement, ids: number[]) =>
  invoke<Overview | null>("arrange_list", { list, arrangement, ids });

export const listRows = (list: number, start: number, count: number) =>
  invoke<Entry[]>("list_rows", { list, start, count });
/** All ids from one row to another. */
export const idsBetween = (list: number, from: number, to: number) =>
  invoke<number[]>("ids_between", { list, from, to });
/** The next row from `start` on, and after the last one again from the top. */
export const rowStartingWith = (list: number, letters: string, start: number) =>
  invoke<number | null>("row_starting_with", { list, letters, start });

export const drives = () => invoke<Drive[]>("drives");
/** What these folders are called on the screen. */
export const nameFolders = (paths: string[]) => invoke<Place[]>("name_folders", { paths });
/** Nothing comes back when Explorer shows that place. Fails with a `NotOpened`. */
export const goTo = (typed: string) => invoke<Address | null>("go_to", { typed });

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
