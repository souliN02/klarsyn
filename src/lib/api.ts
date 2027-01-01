import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Action } from "./rust/Action";
import type { Address } from "./rust/Address";
import type { Answer } from "./rust/Answer";
import type { Arrangement } from "./rust/Arrangement";
import type { Dragged } from "./rust/Dragged";
import type { Drive } from "./rust/Drive";
import type { Entry } from "./rust/Entry";
import type { Items } from "./rust/Items";
import type { Job } from "./rust/Job";
import type { Loaded } from "./rust/Loaded";
import type { Opened } from "./rust/Opened";
import type { Overview } from "./rust/Overview";
import type { Place } from "./rust/Place";
import type { Rows } from "./rust/Rows";
import type { Settings } from "./rust/Settings";
import type { Sorting } from "./rust/Sorting";
import type { Status } from "./rust/Status";

/** How many names there are, and how complete that is. Fails with a `Problem`. */
export const status = () => invoke<Status>("status");

/** Opens a file. For a shortcut to a folder, that folder comes back. Fails with a `NotOpened`. */
export const open = (path: string) => invoke<string | null>("open", { path });

/** Makes a list of what is in a folder, and finds the row of `name`. Fails with a `NotOpened`. */
export const openFolder = (folder: string, arrangement: Arrangement, name: string | null) =>
  invoke<Opened>("open_folder", { folder, arrangement, name });
/**
 * Makes a list of the names that fit, everywhere or only in this folder. `id` goes up with every
 * search, and there is no answer when a newer one was sent. `path` is a file to find the row of.
 * Without the service only the folder is searched.
 */
export const openSearch = (
  id: number,
  query: string,
  folder: string,
  everywhere: boolean,
  sorting: Sorting,
  path: string | null,
) => invoke<Opened | null>("open_search", { id, query, folder, everywhere, sorting, path });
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
/** The rows with these real names, as the id and the row of each. */
export const findRows = (list: number, names: string[]) =>
  invoke<[id: number, row: number][]>("find_rows", { list, names });
/** The selected rows, also those that were scrolled away, but not more than `most`. */
export const chosenRows = (rows: Rows, most: number) =>
  invoke<Entry[]>("chosen_rows", { rows, most });

/** Waits at most a tenth of a second, so a small job is done when it comes back. */
export const startAction = (action: Action) => invoke<Job>("start_action", { action });
/** A job that is done is in the answer once. */
export const jobs = () => invoke<Job[]>("jobs");
/** `forAll` gives the same answer to the other questions like this one. */
export const answerJob = (job: number, answer: Answer, forAll: boolean) =>
  invoke<void>("answer_job", { job, answer, forAll });
export const stopJob = (job: number) => invoke<void>("stop_job", { job });

/** Drags these files as Windows does, also into other programs. This is done when the drag is over. */
export const startDrag = (items: Items) => invoke<void>("start_drag", { items });
/** Says which folder is under the pointer while files are over the window, or that there is none. */
export const aim = (folder: string | null) => invoke<void>("aim", { folder });
/** Tells what happens to files over the window. Returns a function that stops it. */
export function watchDrags(tell: (dragged: Dragged) => void) {
  const stop = listen<Dragged>("drag", ({ payload }) => tell(payload));
  return () => {
    stop.then((unlisten) => unlisten());
  };
}

export const putOnClipboard = (items: Items, isCut: boolean) =>
  invoke<void>("put_on_clipboard", { items, isCut });
/** As text, with one path on every line. */
export const copyPaths = (items: Items) => invoke<void>("copy_paths", { items });
/** There are files on the clipboard. */
export const canPaste = () => invoke<boolean>("can_paste");

/** Lets somebody choose the program. Fails with a `NotOpened`, and so do the next three. */
export const openWith = (path: string) => invoke<void>("open_with", { path });
export const showProperties = (path: string) => invoke<void>("show_properties", { path });
export const openTerminal = (folder: string) => invoke<void>("open_terminal", { folder });
export const openCode = (folder: string) => invoke<void>("open_code", { folder });
/** VS Code is installed. */
export const hasCode = () => invoke<boolean>("has_code");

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
