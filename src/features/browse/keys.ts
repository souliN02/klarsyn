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

export type Shortcut = "back" | "forward" | "up" | "search" | "search_here" | "address";

/** What a key does wherever the cursor is. In a text field, Backspace only deletes. */
export function shortcut(
  {
    key,
    ctrlKey,
    shiftKey,
    altKey,
  }: Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey">,
  isInField: boolean,
): Shortcut | undefined {
  if (altKey && !ctrlKey) {
    if (key === "ArrowLeft") return "back";
    if (key === "ArrowRight") return "forward";
    if (key === "ArrowUp") return "up";
  }
  if (ctrlKey && !altKey) {
    if (key.toLowerCase() === "f") return shiftKey ? "search_here" : "search";
    if (key.toLowerCase() === "l") return "address";
  }
  if (key === "Backspace" && !isInField && !ctrlKey && !altKey) return "back";
  return undefined;
}
