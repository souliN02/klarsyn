import { expect, test, vi } from "vitest";
import { PAGE } from "../../lib/pages";
import { nameOf, parentOf, wayTo } from "../../lib/paths";
import type { Settings } from "../../lib/rust/Settings";
import { Choices } from "../../lib/settings";
import { en } from "../../locales/en";
import { BY_NAME, fakeRust, many } from "./fakeRust";
import { enterDoes, shortcut } from "./keys";
import { HEADING, layout, MOST_ROWS } from "./layout";
import { BEST_FIRST, List, type Press } from "./list";
import { Pane } from "./pane";
import { everything, isSelected, NOTHING, only, sizeOf, toggle, without } from "./selection";

const press = (key: string, more: Partial<Press> = {}): Press => ({
  key,
  ctrlKey: false,
  shiftKey: false,
  altKey: false,
  timeStamp: 0,
  ...more,
});

/** The names that are selected. */
const selected = (list: List) => {
  const names: string[] = [];
  for (let row = 0; row < list.view.rows; row++) {
    const entry = list.row(row);
    if (entry && isSelected(list.view.selection, entry.id)) names.push(entry.name);
  }
  return names;
};

const at = (folder: string) => ({ folder, query: "", everywhere: true });
const search = (query: string) => ({ folder: "C:\\a", query, everywhere: true });
const BEST = { ...BY_NAME, sorting: BEST_FIRST };
const ROW = 34;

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
  const folder = new List(fakeRust({ "C:\\a": ["a", "b", "c", "d", "e"] }).api);
  folder.page = 3;
  await folder.open(at("C:\\a"), BY_NAME);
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
    for (const one of presses) expect(folder.press(one)).toBe(true);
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
    expect(folder.press(other)).toBe(false);
  }
});

test("the first arrow key selects the first row", async () => {
  const folder = new List(fakeRust({ "C:\\a": ["a", "b"] }).api);
  await folder.open(at("C:\\a"), BY_NAME);
  folder.press(press("ArrowDown"));
  expect(selected(folder)).toEqual(["a"]);
  folder.press(press("ArrowDown"));
  expect(selected(folder)).toEqual(["b"]);
});

test("letters lead to names", async () => {
  const folder = new List(fakeRust({ "C:\\a": ["bil", "bus", "by", "ø l"] }).api);
  await folder.open(at("C:\\a"), BY_NAME);
  const type = async (key: string, timeStamp: number, more = {}) => {
    folder.press(press(key, { timeStamp, ...more }));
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
  const { api, change } = fakeRust({ "C:\\a": many(1000) });
  const folder = new List(api);
  await folder.open(at("C:\\a"), BY_NAME);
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
  const { api, change } = fakeRust({ "C:\\a": many(100) });
  const folder = new List(api);
  await folder.open(at("C:\\a"), BY_NAME);
  change("C:\\a", ["a", ...many(100)]);
  await folder.check();
  expect(folder.view.scroll).toEqual({ top: 0 });
  expect(folder.row(0)?.name).toBe("a");
});

test("a folder that goes away says so, and comes back", async () => {
  const { api, change } = fakeRust({ "C:\\a": ["a"] });
  const folder = new List(api);
  await folder.open(at("C:\\a"), BY_NAME);
  change("C:\\a", undefined);
  await folder.check();
  expect(folder.view.problem).toBe("gone");
  change("C:\\a", ["a", "b"]);
  await folder.check();
  expect(folder.view).toMatchObject({ problem: null, rows: 2 });
  await folder.open(at("C:\\b"), BY_NAME);
  expect(folder.view).toMatchObject({ problem: "gone", list: 0, source: at("C:\\b"), rows: 0 });
  expect(folder.current()).toBeUndefined();
});

test("sorting goes to the top, or to what is selected", async () => {
  const folder = new List(fakeRust({ "C:\\a": many(1000) }).api);
  await folder.open(at("C:\\a"), BY_NAME);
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

test("after sorting, the arrow keys begin at the top again", async () => {
  const folder = new List(fakeRust({ "C:\\a": many(100) }).api);
  await folder.open(at("C:\\a"), BY_NAME);
  await folder.arrange({ ...BY_NAME, sorting: { by: "name", descending: true } });
  expect([folder.view.cursor, folder.current()?.name]).toEqual([0, "file 00099"]);
  folder.press(press("ArrowDown"));
  expect(selected(folder)).toEqual(["file 00099"]);
});

test("a slow folder is never shown over a newer one", async () => {
  const { api, open } = fakeRust({ "C:\\slow": ["old"], "C:\\fast": ["new"] });
  const { openFolder } = api;
  let answer = () => {};
  const wait = new Promise<void>((done) => {
    answer = done;
  });
  const slowly: typeof openFolder = vi.fn(async (folder, arrangement, name) => {
    if (folder === "C:\\slow") await wait;
    return openFolder(folder, arrangement, name);
  });
  const folder = new List({ ...api, openFolder: slowly });
  const slow = folder.open(at("C:\\slow"), BY_NAME);
  await folder.open(at("C:\\fast"), BY_NAME);
  answer();
  await slow;
  expect(folder.view.source.folder).toBe("C:\\fast");
  expect([...open.values()].map(({ folder }) => folder)).toEqual(["C:\\fast"]);
});

test("rows further down come page by page, and only the ones that are needed", async () => {
  const { api } = fakeRust({ "C:\\a": many(20_000) });
  const { listRows } = api;
  const list = new List(api);
  await list.open(at("C:\\a"), BY_NAME);
  listRows.mockClear();
  await list.need(0, PAGE - 1);
  expect(listRows).not.toHaveBeenCalled(); // they came with the folder
  expect(list.row(PAGE + 2)).toBeUndefined();
  await list.need(PAGE - 10, PAGE + 30);
  expect(list.row(PAGE + 2)?.name).toBe("file 00202");

  // While one page is on its way only the last wish counts
  const wishes = [10_050, 13_050, 15_050, 17_050].map((row) => list.need(row, row + 20));
  await Promise.all(wishes);
  await vi.waitFor(() => expect(list.row(17_060)?.name).toBe("file 17060"));
  expect(listRows).toHaveBeenCalledTimes(3);

  // Old pages are forgotten and come back when they are needed
  for (let page = 40; page < 80; page++) await list.need(page * PAGE, page * PAGE + 10);
  expect(list.row(PAGE + 2)).toBeUndefined();
  await list.need(PAGE + 2, PAGE + 3);
  expect(list.row(PAGE + 2)?.name).toBe("file 00202");
});

test("the first result is selected, and all of them are there when they are needed", async () => {
  const { api } = fakeRust({ "C:\\a": ["z", ...many(500)] });
  const list = new List(api);
  await list.open(search("file"), BEST);
  expect(list.view).toMatchObject({ rows: 500, isReading: true, cursor: 0, scroll: { top: 0 } });
  expect([selected(list), list.current()?.path]).toEqual([["file 00000"], "C:\\a\\file 00000"]);
  expect(api.listRows).not.toHaveBeenCalled(); // whoever types waits for one answer only
  // Not in the way of somebody who is still typing
  await list.look();
  expect(list.view.isReading).toBe(true);

  await list.selectAll();
  expect(list.view.isReading).toBe(false);
  expect(sizeOf(list.view.selection)).toBe(500);
  // Keys that lead further than the first rows wait for the others too
  await list.open(search("file"), BEST);
  list.press(press("End"));
  await vi.waitFor(() => expect(list.current()?.name).toBe("file 00499"));
});

test("everything is selected, also while an older search is still being read", async () => {
  const { api } = fakeRust({ "C:\\a": [...many(300), ...many(400, "other")] });
  const { checkList } = api;
  let go = () => {};
  const slowly = new Promise<void>((done) => {
    go = done;
  });
  api.checkList = async (list, ids) => {
    if (list === 1) await slowly;
    return checkList(list, ids);
  };
  const list = new List(api);
  await list.open(search("file"), BEST);
  const older = list.check();
  await list.open(search("other"), BEST);
  const all = list.selectAll();
  go();
  await Promise.all([older, all]);
  await list.need(200, 399);
  expect([sizeOf(list.view.selection), selected(list).length]).toEqual([400, 400]);
});

test("a click with Shift reaches results that weren't there yet", async () => {
  const list = new List(fakeRust({ "C:\\a": many(500) }).api);
  await list.open(search("file"), BEST);
  await list.select(1);
  await list.select(449, "range");
  expect(sizeOf(list.view.selection)).toBe(449);
});

test("older results stay until the newer ones are there, and late ones are not shown", async () => {
  const { api, open } = fakeRust({ "C:\\a": ["bud", "bus"] });
  const { openSearch } = api;
  const waiting = new Map<string, () => void>();
  api.openSearch = vi.fn(async (id, query, ...rest) => {
    await new Promise<void>((done) => waiting.set(query, done));
    return openSearch(id, query, ...rest);
  });
  const list = new List(api);
  const typed = ["b", "bu", "bud"].map((query) => list.open(search(query), BEST));
  waiting.get("bu")?.();
  waiting.get("bud")?.();
  await typed[2];
  expect(list.view).toMatchObject({ source: { query: "bud" }, rows: 1 });
  waiting.get("b")?.();
  await Promise.all(typed);
  expect(list.view.source.query).toBe("bud");
  expect(open.size).toBe(1);

  const more = list.open(search("bus"), BEST);
  expect(selected(list)).toEqual(["bud"]);
  waiting.get("bus")?.();
  await more;
  expect(selected(list)).toEqual(["bus"]);
});

test("a list knows whether it is the one that is wanted", async () => {
  const list = new List(fakeRust({ "C:\\a": ["bud"], "C:\\b": [] }).api);
  const wanted = search("bud");
  expect(list.isAbout(at(""))).toBe(false);
  await list.open(wanted, BEST);
  expect(list.isAbout({ ...wanted })).toBe(true);
  const others = [{ folder: "C:\\b" }, { query: "bu" }, { everywhere: false }];
  for (const other of others) expect(list.isAbout({ ...wanted, ...other })).toBe(false);
  // Where a search would look makes no difference to a folder
  await list.open(at("C:\\a"), BY_NAME);
  expect(list.isAbout({ ...at("C:\\a"), everywhere: false })).toBe(true);
});

test("a search that was stopped by one in the other pane is done again", async () => {
  const { api } = fakeRust({ "C:\\a": ["bud"] });
  api.openSearch.mockResolvedValueOnce(null);
  const list = new List(api);
  await list.open(search("bud"), BEST);
  expect(selected(list)).toEqual(["bud"]);
  const [first, second] = api.openSearch.mock.calls.map(([id]) => id);
  expect(second).toBeGreaterThan(first ?? 0);
});

test("results are live, and the first one is selected as long as nobody has chosen", async () => {
  const { api, change } = fakeRust({ "C:\\a": ["x"], "C:\\Windows": ["file"] });
  const list = new List(api);
  await list.open(search("new"), BEST);
  expect(list.view).toMatchObject({ rows: 0, found: { total: 0 } });
  change("C:\\a", ["new 1", "x"]);
  await list.check();
  expect(selected(list)).toEqual(["new 1"]);
  // The file keeps the cursor, also when it isn't the first one any more
  change("C:\\a", ["new 0", "new 1", "x"]);
  await list.check();
  expect([list.current()?.name, ...selected(list)]).toEqual(["new 1", "new 1"]);
  change("C:\\a", ["new 0", "x"]);
  await list.check();
  expect(selected(list)).toEqual(["new 0"]);
});

test("sorted results start at the top, unless somebody has chosen a file", async () => {
  const list = new List(fakeRust({ "C:\\a": many(150) }).api);
  await list.open(search("file"), BEST);
  const largest = { ...BY_NAME, sorting: { by: "size" as const, descending: true } };
  await list.arrange(largest);
  expect(list.view).toMatchObject({ sorting: largest.sorting, cursor: 0, scroll: { top: 0 } });
  // Enter must not open a file that is somewhere else by now
  expect([selected(list), list.current()?.name]).toEqual([["file 00149"], "file 00149"]);
  await list.select(140);
  await list.arrange(BEST);
  expect([list.current()?.name, list.view.cursor]).toEqual(["file 00009", 9]);
  expect(list.view.scroll).toEqual({ top: 4 * 48 + HEADING });
});

test("with too many results the best ones come first, whatever was chosen", async () => {
  const { api, change } = fakeRust({ "C:\\a": many(50) }, 40);
  const list = new List(api);
  const largest = { by: "size" as const, descending: true };
  await list.open(search("file"), { ...BY_NAME, sorting: largest });
  expect(list.view).toMatchObject({ sorting: BEST_FIRST, found: { is_cut: true } });
  change("C:\\a", many(30));
  await list.check();
  expect(list.view).toMatchObject({ sorting: largest, found: { is_cut: false } });
});

test("results have a heading for names and one for system folders", () => {
  const found = (total: number, in_system_folders: number, is_cut = false) =>
    ({ total, in_system_folders, is_cut, state: "up_to_date", walked: null }) as const;
  const kinds = (total: number, system: number) => {
    const list = layout(total, found(total, system));
    const lines = Array.from({ length: list.lines }, (_, line) => list.at(line));
    let top = 0;
    lines.forEach((line, at) => {
      if (line.is === "row") {
        expect([list.lineOf(line.row), list.topOf(line.row)]).toEqual([at, top]);
        expect([top, top + list.rowHeight - 1].map(list.rowAt)).toEqual([line.row, line.row]);
      }
      top += list.heightOf(at);
    });
    return lines.map((line) => (line.is === "row" ? line.row : line.is));
  };
  expect(kinds(0, 0)).toEqual([]);
  expect(kinds(2, 0)).toEqual(["names", 0, 1]);
  expect(kinds(2, 2)).toEqual(["system", 0, 1]);
  expect(kinds(3, 1)).toEqual(["names", 0, 1, "system", 2]);

  const cut = layout(10_000, found(1_500_000, 1_495_000, true));
  expect(cut.at(5001)).toEqual({ is: "system", files: 1_495_000 });
  expect([cut.at(cut.lines - 2), cut.at(cut.lines - 1)]).toEqual([
    { is: "row", row: 9999 },
    { is: "end" },
  ]);
  // So many names before the system folders that their heading is never reached
  expect(layout(10_000, found(900_000, 100_000, true)).lines).toBe(10_002);

  const folder = layout(3, null);
  expect([folder.lines, folder.at(0), folder.topOf(2), folder.rowAt(ROW)]).toEqual([
    3,
    { is: "row", row: 0 },
    2 * ROW,
    1,
  ]);
  const long = layout(MOST_ROWS + 1, null);
  expect([long.lines, long.at(MOST_ROWS)]).toEqual([MOST_ROWS + 1, { is: "end" }]);
  expect(MOST_ROWS * ROW + HEADING).toBeLessThan(2 ** 24);
});

const drive = () =>
  fakeRust({ "C:\\": ["Users"], "C:\\Users": ["me", "you"], "C:\\Users\\you": many(500) });

test("back, forward and up go where somebody would expect", async () => {
  const pane = new Pane(drive().api, () => BY_NAME, "C:\\Users\\you");
  const at = () => [
    pane.view.step.folder,
    pane.folder.view.source.folder,
    pane.folder.current()?.name,
  ];
  await pane.wake();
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
  const { api, open } = drive();
  const pane = new Pane(api, () => BY_NAME, "C:\\Users");
  const step = () => [pane.view.step.folder, pane.view.step.query];
  const asked = () => api.openSearch.mock.lastCall?.slice(1, 4);
  await pane.wake();
  for (const typed of ["f", "fi", "file"]) await pane.type(typed);
  await pane.results.select(300);
  pane.results.top = 14_000;
  expect(asked()).toEqual(["file", "C:\\Users", true]);
  await pane.showInFolder("C:\\Users\\you\\file 00007");
  expect(step()).toEqual(["C:\\Users\\you", ""]);
  expect([pane.list, pane.folder.view.cursor]).toEqual([pane.folder, 7]);

  // The results are still there, exactly as they were
  api.openSearch.mockClear();
  await pane.back();
  expect([step()[1], pane.list]).toEqual(["file", pane.results]);
  expect(pane.results.current()?.name).toBe("file 00300");
  expect(api.openSearch).not.toHaveBeenCalled();
  // After another search they are found again
  await pane.forward();
  await pane.type("me");
  await pane.back();
  await pane.back();
  expect([pane.results.current()?.name, pane.results.top]).toEqual(["file 00300", 14_000]);

  pane.searchIn(false);
  expect(asked()).toEqual(["file", "C:\\Users", false]);
  // Clearing the field leads back to the folder
  await pane.type("");
  expect(step()).toEqual(["C:\\Users", ""]);
  expect(pane.folder.view.source.folder).toBe("C:\\Users");
  expect(pane.view).toMatchObject({ canGoBack: false, canGoForward: true });
  api.openFolder.mockClear();
  await pane.forward();
  await pane.back();
  expect(api.openFolder).not.toHaveBeenCalled();
  expect(open.size).toBe(2); // nothing is left open that nobody can see any more
});

test("until there are results the folder is on the screen, and never older results", async () => {
  const { api } = drive();
  const pane = new Pane(api, () => BY_NAME, "C:\\Users");
  await pane.wake();
  const typed = pane.type("you");
  expect(pane.list).toBe(pane.folder);
  await typed;
  expect(pane.list).toBe(pane.results);
  await pane.type("");
  const again = pane.type("m");
  expect(pane.list).toBe(pane.folder);
  await again;
  // Spaces are nothing to look for
  await pane.type("  ");
  expect([pane.list, api.openSearch.mock.calls.length]).toEqual([pane.folder, 2]);

  await pane.type("me");
  await pane.open("C:\\");
  await pane.type("you");
  await pane.back();
  const back = pane.back();
  expect(pane.list).toBe(pane.folder); // and not the results for "you"
  await back;
  expect(pane.list.current()?.name).toBe("me");
});

test("typing puts the best match first again, and going back brings the chosen order", async () => {
  const { api } = drive();
  const pane = new Pane(api, () => BY_NAME, "C:\\Users");
  await pane.wake();
  await pane.type("file");
  const largest = { by: "size" as const, descending: true };
  await pane.sort(largest);
  expect(pane.results.view.sorting).toEqual(largest);
  expect(selected(pane.results)).toEqual(["file 00499"]);
  await pane.open("C:\\");
  await pane.type("me"); // so the other results are gone
  await pane.back();
  await pane.back();
  expect(pane.results.view.sorting).toEqual(largest);
  await pane.type("file 001");
  expect(pane.results.view.sorting).toEqual(BEST_FIRST);
  expect(selected(pane.results)).toEqual(["file 00100"]);
});

test("Enter opens what was typed, also when the rows aren't there yet", async () => {
  const { api } = drive();
  const pane = new Pane(api, () => BY_NAME, "C:\\Users");
  await pane.wake();
  pane.type("m");
  pane.type("you");
  expect((await pane.chosen())?.path).toBe("C:\\Users\\you");
});

test("a result in the folder that is open already gets the cursor", async () => {
  const pane = new Pane(drive().api, () => BY_NAME, "C:\\Users");
  await pane.wake();
  await pane.type("you");
  await pane.showInFolder("C:\\Users\\you");
  expect(pane.view.step.query).toBe("");
  expect(pane.folder.row(pane.folder.view.cursor)?.name).toBe("you");
});

test("a pane says what went wrong until something else is done", async () => {
  const { api } = drive();
  const pane = new Pane(api, () => BY_NAME, "C:\\Users");
  await pane.wake();
  const said = () => pane.view.notice?.(en);
  const file = { path: "C:\\Users\\a.txt", name: "a.txt", is_folder: false };
  api.open.mockRejectedValueOnce("gone");
  await pane.openItem(file);
  expect(said()).toBe(en.gone("a.txt"));
  api.open.mockRejectedValueOnce({ refused: "No." });
  await pane.openItem(file);
  expect(said()).toBe(en.refused("a.txt", "No."));
  await pane.goTo("C:\\Nowhere");
  expect(said()).toBe(en.noAddress("C:\\Nowhere"));
  await pane.open("C:\\Users"); // where it is already
  expect(said()).toBeUndefined();
  // A shortcut to a folder
  api.open.mockResolvedValueOnce("C:\\Users\\you");
  await pane.openItem(file);
  expect([said(), pane.view.step.folder]).toEqual([undefined, "C:\\Users\\you"]);
  expect([pane.takeKeys(), pane.takeKeys()]).toEqual([true, false]);
});

test("keys that work everywhere", () => {
  const key = (name: string, more: Partial<Press> = {}, isInField = false) =>
    shortcut(press(name, more), isInField);
  const [ctrl, alt] = [{ ctrlKey: true }, { altKey: true }];
  const both = { ...ctrl, shiftKey: true };
  expect(key("ArrowLeft", alt)).toBe("back");
  expect(key("ArrowRight", alt)).toBe("forward");
  expect(key("ArrowUp", alt)).toBe("up");
  expect(key("f", ctrl)).toBe("search");
  expect(key("F", both)).toBe("search_here");
  expect(key("l", ctrl)).toBe("address");
  expect([key("Backspace"), key("Backspace", {}, true)]).toEqual(["back", undefined]);
  expect([key("t", ctrl), key("T", both)]).toEqual(["new_tab", "reopen_tab"]);
  expect([key("w", ctrl), key("Tab", ctrl), key("Tab", both)]).toEqual([
    "close_tab",
    "next_tab",
    "previous_tab",
  ]);
  expect([key("1", ctrl), key("2", ctrl), key("F6", {}, true)]).toEqual([
    "one_pane",
    "two_panes",
    "switch_pane",
  ]);
  // With both it is AltGr on a Danish keyboard, which only types a character
  for (const name of ["l", "2", "t"]) expect(key(name, { ...ctrl, ...alt })).toBeUndefined();
  for (const name of ["ArrowLeft", "t", "1", "Tab"]) expect(key(name)).toBeUndefined();

  const enter = [{}, { ctrlKey: true }, { shiftKey: true }].map((held) =>
    enterDoes(press("Enter", held)),
  );
  expect(enter).toEqual(["open", "open_in_tab", "open_beside"]);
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
    tabs: [],
    tab: 0,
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
  const loadSettings = async () => ({ settings, was_broken: false });
  const choices = new Choices({ loadSettings, saveSettings }, () => {});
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

test("a choice that can't be saved still counts, and the reason is told", async () => {
  const reasons: string[] = [];
  let isFull = true;
  const saveSettings = async () => {
    if (isFull) throw "The disk is full.";
  };
  const loadSettings = () => Promise.reject("not needed here");
  const choices = new Choices({ loadSettings, saveSettings }, (reason) => reasons.push(reason));
  await choices.change({ language: "da" });
  isFull = false;
  await choices.change({ hidden_files: true });
  expect(choices.view.settings).toMatchObject({ language: "da", hidden_files: true });
  expect(reasons).toEqual(["The disk is full."]);
});
