import type { Column } from "../../lib/rust/Column";
import type { Entry } from "../../lib/rust/Entry";
import type { Sorting } from "../../lib/rust/Sorting";
import type { Text } from "../../locales/en";
import { BEST_FIRST, type ListView } from "../browse/list";
import { sizeOf } from "../browse/selection";

/** The commands that are in the menu. The others only have a key. */
type InMenu = keyof Text["commands"];

/** What the best results come first by isn't a column. */
export type Sortable = Exclude<Column, "best">;
const COLUMNS: Sortable[] = ["name", "modified", "size"];

/** One line of the menu. The ones with a column sort the list by it. */
export type Choice =
  | {
      does: InMenu;
      /** Its key does something else with this file. */
      hasNoKey?: boolean;
    }
  | { sortsBy: Sortable };

/** The order after a click on a column, in the menu and above the list. */
export function nextSorting({ sorting, found }: ListView, by: Sortable): Sorting {
  const isOn = sorting.by === by;
  // The newest and the largest files are what people look for
  const first = by !== "name";
  // The third click on a column of results puts the best ones first again
  if (found && isOn && sorting.descending !== first) return BEST_FIRST;
  return { by, descending: isOn ? !sorting.descending : first };
}

const doing = (...commands: InMenu[]): Choice[] => commands.map((does) => ({ does }));

/**
 * What a right-click offers, in groups. It follows from what the window knows already, so nothing
 * has to be waited for. `entry` is the file with the cursor.
 */
export function menuFor(
  { selection, found }: ListView,
  entry: Entry | undefined,
  hasCode: boolean,
): Choice[][] {
  const count = sizeOf(selection);
  const sorting = COLUMNS.map((sortsBy) => ({ sortsBy }));
  if (count === 0) {
    if (found) return [sorting];
    return [
      doing("new_folder", "new_file", "paste"),
      sorting,
      hasCode ? doing("terminal", "code") : doing("terminal"),
      doing("properties"),
    ];
  }
  const clipboard = doing("cut", "copy", "copy_path");
  if (count > 1) return [doing("open"), clipboard, doing("recycle")];
  const isFolder = entry?.is_folder ?? false;
  const open = isFolder ? doing("open", "open_in_tab", "open_beside") : doing("open", "open_with");
  // Ctrl+Enter shows a file in its folder, but it opens a folder in a new tab
  if (found) open.push({ does: "show_in_folder", hasNoKey: isFolder });
  return [open, clipboard, doing("rename", "recycle"), doing("properties")];
}
