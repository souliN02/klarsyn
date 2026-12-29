const within = (row: number, rows: number) => Math.max(0, Math.min(rows - 1, row));

/** The row that a key leads to, or nothing for a key that doesn't move the cursor. */
export function rowAfter(key: string, row: number, rows: number, page: number) {
  const places: Record<string, number> = {
    ArrowDown: row + 1,
    ArrowUp: row - 1,
    PageDown: row + page,
    PageUp: row - page,
    Home: 0,
    End: rows - 1,
  };
  const place = Object.hasOwn(places, key) ? places[key] : undefined;
  return place === undefined ? undefined : within(place, rows);
}

export type Shortcut =
  | "back"
  | "forward"
  | "up"
  | "search"
  | "search_here"
  | "address"
  | "new_tab"
  | "close_tab"
  | "reopen_tab"
  | "next_tab"
  | "previous_tab"
  | "one_pane"
  | "two_panes"
  | "switch_pane";

/** Ctrl and Alt together is AltGr on a Danish keyboard, which types a character. So none has both. */
const SHORTCUTS: Partial<Record<string, Shortcut>> = {
  "alt+arrowleft": "back",
  backspace: "back",
  "alt+arrowright": "forward",
  "alt+arrowup": "up",
  "ctrl+f": "search",
  "ctrl+shift+f": "search_here",
  "ctrl+l": "address",
  "ctrl+t": "new_tab",
  "ctrl+w": "close_tab",
  "ctrl+shift+t": "reopen_tab",
  "ctrl+tab": "next_tab",
  "ctrl+shift+tab": "previous_tab",
  "ctrl+1": "one_pane",
  "ctrl+2": "two_panes",
  f6: "switch_pane",
};

type Chord = Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey">;

/** What a key does wherever the cursor is. In a text field, Backspace only deletes. */
export function shortcut({ key, ctrlKey, shiftKey, altKey }: Chord, isInField: boolean) {
  const held = [ctrlKey && "ctrl", altKey && "alt", shiftKey && "shift"].filter(Boolean);
  const chord = [...held, key.toLowerCase()].join("+");
  return chord === "backspace" && isInField ? undefined : SHORTCUTS[chord];
}
