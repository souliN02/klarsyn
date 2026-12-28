export const ROW = 48;
export const HEADING = 34;
/**
 * With more rows the list would be taller than 16.7 million pixels. Browsers place things with
 * numbers that can't hold a single pixel from there on, so rows get blurred and out of line.
 */
export const MOST_ROWS = 300_000;

export type Line =
  { is: "names" | "system"; files: number } | { is: "row"; row: number } | { is: "end" };

/** The lines of the list: a heading, the rows under it, and the system folders under their own. */
export function layout(total: number, inSystemFolders: number) {
  const names = total - inSystemFolders;
  const rows = Math.min(total, MOST_ROWS);
  const namesHeading = names > 0 ? 1 : 0;
  const systemHeading = names < rows ? 1 : 0;
  const systemLine = names + namesHeading;
  const end = rows + namesHeading + systemHeading;

  return {
    rows,
    lines: end + (rows < total ? 1 : 0),
    at(line: number): Line {
      if (line === end) return { is: "end" };
      if (namesHeading && line === 0) return { is: "names", files: names };
      if (systemHeading && line === systemLine) return { is: "system", files: inSystemFolders };
      const above = namesHeading + (systemHeading && line > systemLine ? 1 : 0);
      return { is: "row", row: line - above };
    },
    lineOf: (row: number) => row + namesHeading + (row >= names ? systemHeading : 0),
  };
}
