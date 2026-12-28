/** The folders on the way to this one, from the drive on, and this one itself. */
export function wayTo(folder: string) {
  const names = folder.split("\\").filter((name) => name !== "");
  return names.map((name, at) => (at === 0 ? `${name}\\` : names.slice(0, at + 1).join("\\")));
}

/** The folder that this is in, or nothing for a drive. */
export const parentOf = (path: string) => wayTo(path).at(-2) ?? null;

export const nameOf = (path: string) => path.split("\\").findLast((name) => name !== "") ?? path;

/** Windows sees no difference between capitals and small letters in a path. */
export const isSame = (one: string, other: string) => one.toLowerCase() === other.toLowerCase();
