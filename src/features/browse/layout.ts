import type { Found } from "../../lib/rust/Found";

const FOLDER_ROW = 34;
/** A result has its folder under its name. */
const RESULT_ROW = 48;
export const HEADING = 34;
/** How many rows there are above one that is brought into view. */
const ABOVE = 5;
/**
 * With more rows the list would be taller than 16.7 million pixels. Browsers place things with
 * numbers that can't hold a single pixel from there on, so rows get blurred and out of line.
 */
export const MOST_ROWS = 490_000;

export type Line =
  { is: "names" | "system"; files: number } | { is: "row"; row: number } | { is: "end" };

/**
 * The lines of a list, and how far each row is from the first one. Results have a heading above the
 * names and another one above the system folders.
 */
export function layout(rows: number, found: Found | null) {
  const rowHeight = found ? RESULT_ROW : FOLDER_ROW;
  const shown = Math.min(rows, MOST_ROWS);
  const names = found ? found.total - found.in_system_folders : shown;
  const namesHeading = found && names > 0 ? 1 : 0;
  const systemHeading = names < shown ? 1 : 0;
  const systemLine = names + namesHeading;
  const end = shown + namesHeading + systemHeading;
  const isCut = found ? found.is_cut : shown < rows;

  const at = (line: number): Line => {
    if (line === end) return { is: "end" };
    if (namesHeading && line === 0) return { is: "names", files: names };
    if (systemHeading && line === systemLine) {
      return { is: "system", files: found?.in_system_folders ?? 0 };
    }
    return { is: "row", row: line - namesHeading - (line > systemLine ? systemHeading : 0) };
  };
  const lineOf = (row: number) => row + namesHeading + (row >= names ? systemHeading : 0);
  const topOf = (row: number) => row * rowHeight + (lineOf(row) - row) * HEADING;

  return {
    lines: end + (isCut ? 1 : 0),
    rowHeight,
    at,
    /** Another function every time, because the list only looks at the heights again then. */
    keyOf: (line: number) => line,
    lineOf,
    heightOf: (line: number) => (at(line).is === "row" ? rowHeight : HEADING),
    topOf,
    /** How far to scroll, so the row is on the screen with some others above it. */
    topToShow: (row: number) => (row > ABOVE ? topOf(row - ABOVE) : 0),
    /** The first row that is still on the screen when the list is scrolled this far. */
    rowAt(top: number) {
      const below = (headings: number) => Math.floor((top - headings * HEADING) / rowHeight);
      const row = below(namesHeading);
      return row < names ? Math.max(0, row) : Math.max(names, below(namesHeading + systemHeading));
    },
  };
}
