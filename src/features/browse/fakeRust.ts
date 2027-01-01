import { vi } from "vitest";
import type { Action } from "../../lib/rust/Action";
import type { Address } from "../../lib/rust/Address";
import type { Arrangement } from "../../lib/rust/Arrangement";
import type { Entry } from "../../lib/rust/Entry";
import type { Items } from "../../lib/rust/Items";
import type { Job } from "../../lib/rust/Job";
import type { Kind } from "../../lib/rust/Kind";
import type { Opened } from "../../lib/rust/Opened";
import type { Outcome } from "../../lib/rust/Outcome";
import type { Overview } from "../../lib/rust/Overview";
import type { Rows } from "../../lib/rust/Rows";
import type { Sorting } from "../../lib/rust/Sorting";

export const BY_NAME: Arrangement = {
  sorting: { by: "name", descending: false },
  folders_first: true,
  hidden_files: true,
};

/** How many results come at once, as in Rust. */
const FIRST = 200;

type Row = { id: number; name: string; path: string };
type FakeList = {
  folder: string;
  query: string;
  everywhere: boolean;
  isAll: boolean;
  /** How many changes there had been when it was looked at last. */
  seen: number;
  rows: Row[];
};

export const many = (count: number, start = "file") =>
  Array.from({ length: count }, (_, at) => `${start} ${String(at).padStart(5, "0")}`);

/** How a job ended. Without more, everything went well. */
export const done = (more: Partial<Outcome> = {}): Job["stage"] => ({
  is: "done",
  made: [],
  failed: [],
  failures: 0,
  was_stopped: false,
  can_undo: false,
  ...more,
});

const KINDS: Record<Action["do"], Kind> = {
  copy: "copy",
  move: "move",
  paste: "copy",
  recycle: "recycle",
  delete: "delete",
  rename: "rename",
  new_folder: "new",
  new_file: "new",
  undo: "undo",
};

/** For the tests: Rust with a few folders in it, sorted by name. More than `most` results are cut. */
export function fakeRust(folders: Record<string, string[]>, most = 100_000) {
  const lists = new Map<number, FakeList>();
  let [last, newest, changes, lastJob] = [0, 0, 0, 0];

  const named = (path: string): Row => {
    newest += 1;
    return { id: newest, path, name: path.split("\\").at(-1) ?? "" };
  };
  const inFolder = (folder: string) =>
    (folders[folder] ?? []).map((name) => `${folder}\\${name}`.replace("\\\\", "\\"));
  const pathsOf = ({
    folder,
    query,
    everywhere,
  }: Pick<FakeList, "folder" | "query" | "everywhere">) => {
    if (!query) return inFolder(folder);
    const all = Object.keys(folders).flatMap(inFolder);
    const isHere = (path: string) => everywhere || path.startsWith(`${folder}\\`);
    const found = all.filter((path) => isHere(path) && path.split("\\").at(-1)?.includes(query));
    const isSystem = (path: string) => path.startsWith("C:\\Windows");
    return found.toSorted((a, b) => Number(isSystem(a)) - Number(isSystem(b)));
  };
  const rowsOf = (list: number) => {
    const { rows, isAll } = lists.get(list) ?? { rows: [], isAll: true };
    return isAll ? rows : rows.slice(0, FIRST);
  };
  const overview = (list: number, ids: number[], gone: number[] = []): Overview => {
    const { rows, query, isAll } = lists.get(list) ?? { rows: [], query: "", isAll: true };
    const in_system_folders = rows.filter(({ path }) => path.startsWith("C:\\Windows")).length;
    const is_cut = rows.length > most;
    return {
      rows: rows.length,
      left_out: 0,
      is_reading: !isAll,
      newest: Math.max(0, ...rowsOf(list).map(({ id }) => id)),
      gone,
      places: ids.map((id) => {
        const place = rowsOf(list).findIndex((row) => row.id === id);
        return place < 0 ? null : place;
      }),
      found: query
        ? { total: rows.length, in_system_folders, is_cut, state: "up_to_date", walked: null }
        : null,
    };
  };
  const entries = (rows: Row[]): Entry[] =>
    rows.map((row) => ({
      ...row,
      is_hidden: false,
      is_pending: false,
      is_folder: row.path in folders,
      marks: [],
      size: 0,
      modified: 0,
    }));
  const add = (list: FakeList) => {
    last += 1;
    lists.set(last, list);
    return last;
  };
  const sort = (rows: Row[], { by, descending }: Sorting) => {
    if (by === "best") rows.sort((a, b) => a.id - b.id);
    else if (descending) rows.reverse();
  };

  const change = (folder: string, names: string[] | undefined) => {
    if (names) folders[folder] = names;
    else delete folders[folder];
    changes += 1;
  };
  const chosen = ({ list, ids, all }: Rows) =>
    rowsOf(list).filter(
      ({ id }) => ids.includes(id) || (all && id <= all.until && !all.except.includes(id)),
    );
  const pathsIn = (items: Items) => {
    if (items === "dropped") return [];
    return "paths" in items ? items.paths : chosen(items.rows).map(({ path }) => path);
  };
  const split = (path: string): [folder: string, name: string] => {
    const end = path.lastIndexOf("\\");
    return [path.slice(0, end), path.slice(end + 1)];
  };
  const takeAway = (path: string) => {
    const [folder, name] = split(path);
    change(
      folder,
      (folders[folder] ?? []).filter((other) => other !== name),
    );
  };
  const put = (folder: string, name: string) => {
    change(folder, [...(folders[folder] ?? []), name].toSorted());
    return `${folder}\\${name}`;
  };
  /** Does it at once, and gives back what is somewhere else now. */
  const act = (action: Action): string[] => {
    if (action.do === "rename") {
      takeAway(action.path);
      return [put(split(action.path)[0], action.name)];
    }
    if (action.do === "new_folder" || action.do === "new_file") {
      return [put(action.folder, action.name)];
    }
    if (!("items" in action)) return [];
    const paths = pathsIn(action.items);
    if (action.do !== "copy") paths.forEach(takeAway);
    return "into" in action ? paths.map((path) => put(action.into, split(path)[1])) : [];
  };

  const api = {
    openFolder: vi.fn(async (folder: string, _: Arrangement, name: string | null) => {
      const names = folders[folder];
      if (!names) throw "gone";
      const rows = inFolder(folder).map(named);
      const seen = changes;
      const list = add({ folder, query: "", everywhere: false, isAll: true, seen, rows });
      const place = names.indexOf(name ?? "");
      const opened = { list, place: place < 0 ? null : place, overview: overview(list, []) };
      return { ...opened, rows: [] as Entry[] };
    }),
    openSearch: vi.fn(
      async (
        _: number,
        query: string,
        folder: string,
        everywhere: boolean,
        sorting: Sorting,
        path: string | null,
      ): Promise<Opened | null> => {
        const rows = pathsOf({ query, folder, everywhere }).map(named);
        const isAll = rows.length <= FIRST || path !== null || sorting.by !== "best";
        sort(rows, sorting);
        const list = add({ folder, query, everywhere, isAll, seen: changes, rows });
        const place = rows.findIndex((row) => row.path === path);
        return {
          list,
          place: place < 0 ? null : place,
          overview: overview(list, []),
          rows: entries(rows.slice(0, FIRST)),
        };
      },
    ),
    closeList: async (list: number) => {
      lists.delete(list);
    },
    checkList: async (id: number, ids: number[]) => {
      const list = lists.get(id);
      if (!list) return null;
      if (!list.query && !folders[list.folder]) throw "gone";
      const wasAll = list.isAll;
      list.isAll = true;
      if (list.seen === changes) return wasAll ? null : overview(id, ids);
      list.seen = changes;
      const known = new Map(list.rows.map((row) => [row.path, row]));
      list.rows = pathsOf(list).map((path) => known.get(path) ?? named(path));
      const left = new Set(list.rows);
      const gone = [...known.values()].filter((row) => !left.has(row));
      return overview(
        id,
        ids,
        gone.map((row) => row.id),
      );
    },
    arrangeList: async (list: number, { sorting }: Arrangement, ids: number[]) => {
      const { rows = [] } = lists.get(list) ?? {};
      sort(rows, sorting);
      return overview(list, ids);
    },
    listRows: vi.fn(async (list: number, start: number, count: number) =>
      entries(rowsOf(list).slice(start, start + count)),
    ),
    idsBetween: async (list: number, from: number, to: number) => {
      const [one = 0, other = 0] = overview(list, [from, to]).places.map((place) => place ?? 0);
      const rows = rowsOf(list).slice(Math.min(one, other), Math.max(one, other) + 1);
      return rows.map(({ id }) => id);
    },
    rowStartingWith: async (list: number, letters: string, start: number) => {
      const rows = rowsOf(list);
      const places = rows.map((_, at) => (start + at) % rows.length);
      return places.find((at) => rows[at]?.name.toLowerCase().startsWith(letters)) ?? null;
    },
    findRows: async (list: number, names: string[]) =>
      (lists.get(list)?.rows ?? []).flatMap(({ id, name }, row): [number, number][] =>
        names.includes(name) ? [[id, row]] : [],
      ),
    chosenRows: async (rows: Rows, most: number) => entries(chosen(rows).slice(0, most)),
    startAction: vi.fn(async (action: Action): Promise<Job> => {
      lastJob += 1;
      return { id: lastJob, kind: KINDS[action.do], stage: done({ made: act(action) }) };
    }),
    jobs: vi.fn(async (): Promise<Job[]> => []),
    answerJob: vi.fn(async () => {}),
    stopJob: vi.fn(async () => {}),
    putOnClipboard: vi.fn(async (_items: Items, _isCut: boolean) => {}),
    copyPaths: vi.fn(async (_items: Items) => {}),
    canPaste: vi.fn(async () => true),
    openWith: vi.fn(async (_path: string) => {}),
    showProperties: vi.fn(async (_path: string) => {}),
    openTerminal: vi.fn(async (_folder: string) => {}),
    openCode: vi.fn(async (_folder: string) => {}),
    open: vi.fn(async (_path: string): Promise<string | null> => null),
    goTo: vi.fn(async (typed: string): Promise<Address | null> => {
      if (!folders[typed]) throw "gone";
      return { folder: typed, name: null };
    }),
  };
  return { api, change, open: lists };
}
