import { useEffect, useState } from "react";
import { nameFolders } from "./api";
import { nameOf } from "./paths";
import type { Place } from "./rust/Place";

const known = new Map<string, string>();

/** What Windows calls these folders. Until that is known, it is their name on the disk. */
export function useNames(paths: string[]): Place[] {
  const [, setTimes] = useState(0);
  const unknown = paths.filter((path) => !known.has(path)).join("\n");
  useEffect(() => {
    if (!unknown) return;
    nameFolders(unknown.split("\n")).then((places) => {
      for (const { path, name } of places) known.set(path, name);
      setTimes((times) => times + 1);
    });
  }, [unknown]);
  return paths.map((path) => ({ path, name: known.get(path) ?? nameOf(path) }));
}
