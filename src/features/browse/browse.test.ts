import { expect, test, vi } from "vitest";
import { nameOf, parentOf, wayTo } from "../../lib/paths";
import type { Arrangement } from "../../lib/rust/Arrangement";
import type { Entry } from "../../lib/rust/Entry";
import type { Overview } from "../../lib/rust/Overview";
import type { Settings } from "../../lib/rust/Settings";
import { Choices } from "../../lib/settings";
import { Folder, type Press, ROW } from "./folder";
import { shortcut } from "./keys";
import { Pane } from "./pane";
import { everything, isSelected, NOTHING, only, sizeOf, toggle, without } from "./selection";

const BY_NAME: Arrangement = {
  sorting: { by: "name", descending: false },
  folders_first: true,
  hidden_files: true,
};

/** Rust with a few folders in it, sorted by name. */
function rust(folders: Record<string, string[]>) {
  const lists = new Map<number, { folder: string; rows: { id: number; name: string }[] }>();
  let [last, newest, isNew] = [0, 0, false];
  const rowsOf = (list: number) => lists.get(list)?.rows ?? [];
  const overview = (list: number, ids: number[], gone: number[] = []): Overview => ({
    rows: rowsOf(list).length,
    left_out: 0,
    is_reading: false,
    newest,
    gone,
    places: ids.map((id) => {
      const place = rowsOf(list).findIndex((row) => row.id === id);
      return place < 0 ? null : place;
    }),
  });
  const named = (name: string) => {
    newest += 1;
    return { id: newest, name };
  };
  const api = {
    openFolder: vi.fn(async (folder: string, _: Arrangement, name: string | null) => {
      const names = folders[folder];
      if (!names) throw "gone";
      last += 1;
      lists.set(last, { folder, rows: names.map(named) });
      const place = names.indexOf(name ?? "");
      return { list: last, place: place < 0 ? null : place, overview: overview(last, []) };
    }),
    closeList: async (list: number) => {
      lists.delete(list);
    },
    checkList: async (list: number, ids: number[]) => {
      const { folder, rows } = lists.get(list) ?? { folder: "", rows: [] };
      const names = folders[folder];
      if (!names) throw "gone";
      if (!isNew) return null;
      isNew = false;
      const gone = rows.filter(({ name }) => !names.includes(name)).map(({ id }) => id);
      const known = new Map(rows.map((row) => [row.name, row]));
      lists.set(list, { folder, rows: names.map((name) => known.get(name) ?? named(name)) });
      return overview(list, ids, gone);
    },
    arrangeList: async (list: number, { sorting }: Arrangement, ids: number[]) => {
      if (sorting.descending) rowsOf(list).reverse();
      return overview(list, ids);
    },
    listRows: vi.fn(async (list: number, start: number, count: number): Promise<Entry[]> => {
      const { folder, rows } = lists.get(list) ?? { folder: "", rows: [] };
      return rows.slice(start, start + count).map(({ id, name }) => ({
        id,
        name,
        path: `${folder}\\${name}`,
        is_hidden: false,
        is_folder: false,
        marks: [],
        size: 0,
        modified: 0,
      }));
    }),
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
    search: vi.fn(async () => null),
    rows: async () => null,
    status: async () => ({ names: 0, state: "up_to_date" as const }),
  };
  const change = (folder: string, names: string[] | undefined) => {
    if (names) folders[folder] = names;
    else delete folders[folder];
    isNew = true;
  };
  return { api, change, open: lists };
}

const press = (key: string, more: Partial<Press> = {}): Press => ({
  key,
  ctrlKey: false,
  shiftKey: false,
  altKey: false,
  timeStamp: 0,
  ...more,
});

/** The names that are selected. */
const selected = (folder: Folder) => {
  const names: string[] = [];
  for (let row = 0; row < folder.view.rows; row++) {
    const entry = folder.row(row);
    if (entry && isSelected(folder.view.selection, entry.id)) names.push(entry.name);
  }
  return names;
};

const many = (count: number, start = "file") =>
  Array.from({ length: count }, (_, at) => `${start} ${String(at).padStart(5, "0")}`);

test("files that come after Ctrl+A are not selected", () => {
  const all = everything(10, 8);
  expect([1, 10, 11].map((id) => isSelected(all, id))).toEqual([true, true, false]);
  expect(sizeOf(all)).toBe(8);
  const less = toggle(all, 3);
  expect(isSelected(less, 3)).toBe(false);
  const more = toggle(less, 12);
  expect([isSelected(more, 12), sizeOf(more)]).toEqual([true, 8]);
  expect(sizeOf(toggle(toggle(more, 3), 12))).toBe(8);
  // Gone are one that was selected, one that wasn't, and one that came later
  const fewer = without(more, [1, 3, 12]);
  expect([sizeOf(fewer), isSelected(fewer, 2)]).toEqual([6, true]);
});

test("single rows can be selected and left out again", () => {
  const two = toggle(only([1]), 2);
  expect([...toggle(two, 1).ids]).toEqual([2]);
  expect(sizeOf(without(two, [2, 7]))).toBe(1);
  expect(sizeOf(NOTHING)).toBe(0);
});

test("the mouse and the keys select as they do everywhere else", async () => {
  const folder = new Folder(rust({ "C:\\a": ["a", "b", "c", "d", "e"] }).api);
  await folder.open("C:\\a", BY_NAME);
  expect(selected(folder)).toEqual([]);
  await folder.select(1);
  await folder.select(3, "range");
  expect(selected(folder)).toEqual(["b", "c", "d"]);
  await folder.select(0, "range"); // from the same row as before
  expect(selected(folder)).toEqual(["a", "b"]);
  await folder.select(4, "toggle");
  await folder.select(0, "toggle");
  expect(selected(folder)).toEqual(["b", "e"]);

  const keys = async (...presses: Press[]) => {
    for (const one of presses) expect(folder.press(one, 3)).toBe(true);
    await new Promise((done) => setTimeout(done));
    return [folder.view.cursor, ...selected(folder)];
  };
  expect(await keys(press("Home"))).toEqual([0, "a"]);
  expect(await keys(press("PageDown"))).toEqual([3, "d"]);
  expect(await keys(press("End"), press("ArrowDown"))).toEqual([4, "e"]);
  expect(await keys(press("ArrowUp", { shiftKey: true }))).toEqual([3, "d", "e"]);
  const ctrl = { ctrlKey: true, timeStamp: 5000 };
  expect(await keys(press("ArrowUp", ctrl))).toEqual([2, "d", "e"]);
  expect(await keys(press(" ", ctrl))).toEqual([2, "c", "d", "e"]);
  expect(await keys(press("a", ctrl))).toEqual([2, "a", "b", "c", "d", "e"]);
  expect(await keys(press("Escape"))).toEqual([2]);
  for (const other of [press("Enter"), press("ArrowUp", { altKey: true }), press("f", ctrl)]) {
    expect(folder.press(other, 3)).toBe(false);
  }
});

test("the first arrow key selects the first row", async () => {
  const folder = new Folder(rust({ "C:\\a": ["a", "b"] }).api);
  await folder.open("C:\\a", BY_NAME);
  folder.press(press("ArrowDown"), 9);
  expect(selected(folder)).toEqual(["a"]);
  folder.press(press("ArrowDown"), 9);
  expect(selected(folder)).toEqual(["b"]);
});

test("letters lead to names", async () => {
  const folder = new Folder(rust({ "C:\\a": ["bil", "bus", "by", "ø l"] }).api);
  await folder.open("C:\\a", BY_NAME);
  const type = async (key: string, timeStamp: number, more = {}) => {
    folder.press(press(key, { timeStamp, ...more }), 9);
    await new Promise((done) => setTimeout(done));
    return folder.row(folder.view.cursor)?.name;
  };
  expect(await type("b", 10_000)).toBe("bil");
  expect(await type("b", 10_100)).toBe("bus"); // the same letter goes on to the next
  expect(await type("b", 20_000)).toBe("by");
  expect(await type("b", 30_000)).toBe("bil");
  expect(await type("u", 30_500)).toBe("bus");
  expect(await type("ø", 40_000)).toBe("ø l");
  expect(await type(" ", 40_100)).toBe("ø l"); // a space in a name selects nothing else
  expect(await type("b", 50_000, { ctrlKey: true, altKey: true })).toBe("bil"); // AltGr
});

test("a new file doesn't move the rows on the screen", async () => {
  const { api, change } = rust({ "C:\\a": many(1000) });
  const folder = new Folder(api);
  await folder.open("C:\\a", BY_NAME);
  folder.top = 300 * ROW + 10;
  await folder.need(290, 330);
  await folder.select(305);
  const chosen = folder.row(305);
  await folder.check();
  expect(folder.view.scroll).toEqual({ top: 0 }); // nothing has changed

  change("C:\\a", ["a", "b", ...many(1000).filter((name) => name !== "file 00300")]);
  await folder.check();
  // The first row on the screen is gone, so the next one stays where it is
  expect(folder.view.scroll).toEqual({ top: 301 * ROW + 10 });
  expect(folder.row(302)?.name).toBe("file 00301");
  expect(folder.view).toMatchObject({ cursor: 306, rows: 1001 });
  expect(folder.row(306)).toEqual(chosen);
  expect(selected(folder)).toEqual([chosen?.name]);
});

test("at the top of the list a new file is on the screen", async () => {
  const { api, change } = rust({ "C:\\a": many(100) });
  const folder = new Folder(api);
  await folder.open("C:\\a", BY_NAME);
  change("C:\\a", ["a", ...many(100)]);
  await folder.check();
  expect(folder.view.scroll).toEqual({ top: 0 });
  expect(folder.row(0)?.name).toBe("a");
});

test("a folder that goes away says so, and comes back", async () => {
  const { api, change } = rust({ "C:\\a": ["a"] });
  const folder = new Folder(api);
  await folder.open("C:\\a", BY_NAME);
  change("C:\\a", undefined);
  await folder.check();
  expect(folder.view.problem).toBe("gone");
  change("C:\\a", ["a", "b"]);
  await folder.check();
  expect(folder.view).toMatchObject({ problem: null, rows: 2 });
  await folder.open("C:\\b", BY_NAME);
  expect(folder.view).toMatchObject({ problem: "gone", list: 0, folder: "C:\\b", rows: 0 });
});

test("sorting goes to the top, or to what is selected", async () => {
  const folder = new Folder(rust({ "C:\\a": many(1000) }).api);
  await folder.open("C:\\a", BY_NAME);
  folder.top = 9999;
  const newest = { ...BY_NAME, sorting: { by: "name" as const, descending: true } };
  await folder.arrange(newest);
  expect(folder.view.scroll).toEqual({ top: 0 });
  expect(folder.row(0)?.name).toBe("file 00999");
  await folder.select(9);
  await folder.arrange(newest);
  expect(folder.view.cursor).toBe(990);
  expect(folder.view.scroll).toEqual({ top: 985 * ROW });
  expect(folder.row(990)?.name).toBe("file 00990");
});

test("a slow folder is never shown over a newer one", async () => {
  const { api, open } = rust({ "C:\\slow": ["old"], "C:\\fast": ["new"] });
  const { openFolder } = api;
  let answer = () => {};
  const wait = new Promise<void>((done) => {
    answer = done;
  });
  const slowly: typeof openFolder = vi.fn(async (folder, arrangement, name) => {
    if (folder === "C:\\slow") await wait;
    return openFolder(folder, arrangement, name);
  });
  const folder = new Folder({ ...api, openFolder: slowly });
  const slow = folder.open("C:\\slow", BY_NAME);
  await folder.open("C:\\fast", BY_NAME);
  answer();
  await slow;
  expect(folder.view.folder).toBe("C:\\fast");
  expect([...open.values()].map(({ folder }) => folder)).toEqual(["C:\\fast"]);
});

const drive = () =>
  rust({ "C:\\": ["Users"], "C:\\Users": ["me", "you"], "C:\\Users\\you": many(500) });

test("back, forward and up go where somebody would expect", async () => {
  const pane = new Pane(drive().api, () => BY_NAME);
  const at = () => [pane.view.step.folder, pane.folder.view.folder, pane.folder.current()?.name];
  await pane.start("C:\\Users\\you");
  expect(pane.view).toMatchObject({ canGoBack: false, canGoForward: false });
  await pane.folder.select(321);
  pane.folder.top = 4444;
  await pane.up();
  expect(at()).toEqual(["C:\\Users", "C:\\Users", "you"]); // the folder that it came from
  await pane.up();
  await pane.up(); // there is nothing above a drive
  expect(at()).toEqual(["C:\\", "C:\\", "Users"]);
  await pane.back();
  await pane.back();
  expect(at()).toEqual(["C:\\Users\\you", "C:\\Users\\you", "file 00321"]);
  expect(pane.folder.view.scroll).toEqual({ top: 4444 });
  expect(pane.view).toMatchObject({ canGoBack: false, canGoForward: true });
  await pane.back();
  await pane.forward();
  expect(at()[0]).toBe("C:\\Users");
  await pane.open("C:\\");
  expect(pane.view.canGoForward).toBe(false);
  await pane.open("c:\\"); // it is there already
  await pane.back();
  expect(at()[0]).toBe("C:\\Users");
});

test("a search is a step in the history too", async () => {
  const { api } = drive();
  const pane = new Pane(api, () => BY_NAME);
  const step = () => [pane.view.step.folder, pane.view.step.query];
  await pane.start("C:\\Users");
  for (const typed of ["b", "bu", "bud"]) await pane.type(typed);
  pane.selectResult(2);
  expect(api.search).toHaveBeenLastCalledWith(expect.any(Number), "bud", "C:\\Users", true);
  await pane.showInFolder("C:\\Users\\you\\file 00007");
  expect(step()).toEqual(["C:\\Users\\you", ""]);
  expect(pane.folder.view.cursor).toBe(7);
  await pane.back();
  expect(pane.view.step).toMatchObject({ query: "bud", row: 2 });
  pane.searchIn(false);
  expect(api.search).toHaveBeenLastCalledWith(expect.any(Number), "bud", "C:\\Users", false);
  // Clearing the field leads back to the folder, without reading it again
  await vi.waitFor(() => expect(pane.folder.view.folder).toBe("C:\\Users"));
  api.openFolder.mockClear();
  await pane.type("");
  expect(step()).toEqual(["C:\\Users", ""]);
  expect(pane.view).toMatchObject({ canGoBack: false, canGoForward: true });
  await pane.forward();
  await pane.back();
  expect(api.openFolder).not.toHaveBeenCalled();
});

test("a result in the folder that is open already gets the cursor", async () => {
  const pane = new Pane(drive().api, () => BY_NAME);
  await pane.start("C:\\Users");
  await pane.type("you");
  await pane.showInFolder("C:\\Users\\you");
  expect(pane.view.step.query).toBe("");
  expect(pane.folder.row(pane.folder.view.cursor)?.name).toBe("you");
});

test("keys that work everywhere", () => {
  const key = (name: string, more: Partial<Press> = {}, isInField = false) =>
    shortcut(press(name, more), isInField);
  const [ctrl, alt] = [{ ctrlKey: true }, { altKey: true }];
  expect(key("ArrowLeft", alt)).toBe("back");
  expect(key("ArrowRight", alt)).toBe("forward");
  expect(key("ArrowUp", alt)).toBe("up");
  expect(key("f", ctrl)).toBe("search");
  expect(key("F", { ...ctrl, shiftKey: true })).toBe("search_here");
  expect(key("l", ctrl)).toBe("address");
  expect([key("Backspace"), key("Backspace", {}, true)]).toEqual(["back", undefined]);
  // With both it is AltGr on a Danish keyboard, which only types a character
  expect(key("l", { ...ctrl, ...alt })).toBeUndefined();
  expect(key("ArrowLeft")).toBeUndefined();
});

test("paths are taken apart at the right places", () => {
  expect(wayTo("C:\\")).toEqual(["C:\\"]);
  expect(wayTo("C:\\Users\\me")).toEqual(["C:\\", "C:\\Users", "C:\\Users\\me"]);
  expect([parentOf("C:\\"), parentOf("C:\\a"), parentOf("C:\\a\\b")]).toEqual([
    null,
    "C:\\",
    "C:\\a",
  ]);
  expect([nameOf("C:\\"), nameOf("C:\\a\\b.txt")]).toEqual(["C:", "b.txt"]);
});

test("choices are saved in order, and only folders with another order are remembered", async () => {
  const settings: Settings = {
    version: 1,
    language: "en",
    folder: "C:\\",
    pinned: [],
    folders_first: true,
    hidden_files: true,
    sorted: {},
  };
  const saved: Settings[] = [];
  const saveSettings = async (settings: Settings) => {
    await new Promise((done) => setTimeout(done, saved.length === 0 ? 20 : 0));
    saved.push(settings);
  };
  const choices = new Choices({
    loadSettings: async () => ({ settings, was_broken: false }),
    saveSettings,
  });
  await choices.load();
  const newest = { by: "modified" as const, descending: true };
  choices.sort("C:\\Downloads", newest);
  await choices.change({ language: "da" });
  expect(saved.map(({ language }) => language)).toEqual(["en", "da"]);
  expect(choices.arrangement("C:\\Downloads").sorting).toEqual(newest);
  expect(choices.arrangement("C:\\Other")).toEqual(BY_NAME);
  await choices.sort("C:\\Downloads", BY_NAME.sorting);
  expect(saved.at(-1)?.sorted).toEqual({});
});
