import { expect, test, vi } from "vitest";
import { speak } from "../../lib/language";
import { PAGE } from "../../lib/pages";
import type { Found } from "../../lib/rust/Found";
import type { Item } from "../../lib/rust/Item";
import type { State } from "../../lib/rust/State";
import { HEADING, layout, MOST_ROWS, ROW } from "./layout";
import { Meter } from "./meter";
import { Search } from "./search";

const item = (name: string): Item => ({
  path: `C:\\${name}`,
  name,
  marks: [],
  is_folder: false,
  size: 0,
  modified: 0,
});

const found = (query: string, total: number, state: State = "up_to_date", added = 0): Found => ({
  total,
  in_system_folders: 0,
  added,
  state,
  rows: Array.from({ length: Math.min(total, PAGE + added) }, (_, row) => item(`${query} ${row}`)),
  last: [],
  walked: null,
  problem: null,
});

const status = { names: 5, state: "up_to_date" as State };

/** A service whose answers come when the test says so, in any order. */
function slowService() {
  const answers = new Map<string, (answer: Found | null) => void>();
  const api = {
    search: (_id: number, query: string) =>
      new Promise<Found | null>((resolve) => answers.set(query, resolve)),
    rows: async () => null,
    status: async () => status,
  };
  return { api, answer: (query: string) => answers.get(query)?.(found(query, 3)) };
}

test("an answer that comes too late is not shown", async () => {
  const { api, answer } = slowService();
  const search = new Search(api);
  const typed = ["b", "bu", "bud"].map((query) => search.type(query));
  answer("bud");
  await typed[2];
  expect(search.view.list?.query).toBe("bud");
  answer("b");
  answer("bu");
  await Promise.all(typed);
  expect(search.view.list?.query).toBe("bud");
  expect(search.row(0)?.name).toBe("bud 0");
});

test("older results stay until the newer ones are there, and an empty field has none", async () => {
  const { api, answer } = slowService();
  const search = new Search(api);
  const first = search.type("a");
  answer("a");
  await first;
  const second = search.type("ab");
  expect(search.view.list?.query).toBe("a");
  answer("ab");
  await second;
  const third = search.type(" ");
  answer(" ");
  await third;
  expect(search.view.list).toBeNull();
});

test("a list that isn't complete is made again until it is", async () => {
  let state: State = { building: 40 };
  const ask = vi.fn(async (_id: number, query: string) =>
    found(query, state === "up_to_date" ? 9 : 4, state),
  );
  const search = new Search({
    search: ask,
    rows: async () => null,
    status: async () => ({ names: 5, state }),
  });
  await search.check();
  expect(ask).not.toHaveBeenCalled(); // nothing was typed yet
  await search.type("a");
  expect(search.view.list?.found.total).toBe(4);
  state = "up_to_date";
  await search.check();
  expect(search.view.list?.found.total).toBe(9);
  await search.check();
  expect(ask).toHaveBeenCalledTimes(2);
});

test("a file that is made after the search is found when there was nothing before", async () => {
  let files = 0;
  const ask = vi.fn(async (_id: number, query: string) => found(query, files));
  const search = new Search({ search: ask, rows: async () => null, status: async () => status });
  await search.type("new.txt");
  expect(search.view.list?.found.total).toBe(0);
  files = 1;
  await search.check();
  expect(search.view.list?.found.total).toBe(1);
  files = 2;
  await search.check();
  expect(search.view.list?.found.total).toBe(1); // a list with rows doesn't jump around
});

test("without the service only the folder is searched, and that is said", async () => {
  let runs = true;
  let names = 10;
  const search = new Search({
    search: async (_id, query) => {
      if (runs) return found(query, 2);
      const state = names < 30 ? { building: 0 } : "up_to_date";
      const walked = { names, closed: 0 };
      return { ...found(query, 1, state), walked, problem: "not_running" };
    },
    rows: async () => null,
    status: () => (runs ? Promise.resolve(status) : Promise.reject("not_running")),
  });
  await search.type("a", { folder: "C:\\School", everywhere: true });
  await search.check();
  expect(search.view.list?.folder).toBeNull();
  runs = false;
  await search.check();
  expect(search.view).toMatchObject({ problem: "not_running", status: null });
  expect(search.view.list?.found.total).toBe(2); // still the right answer to what is typed
  await search.type("ab");
  const inFolder = {
    query: "ab",
    folder: "C:\\School",
    found: { total: 1, walked: { names: 10 } },
  };
  expect(search.view).toMatchObject({ problem: "not_running", list: inFolder });
  // The folder isn't read to the end yet
  names = 30;
  await search.check();
  expect(search.view.list?.found.walked?.names).toBe(30);
  // It searches everywhere again as soon as it can
  runs = true;
  await search.check();
  const everywhere = { query: "ab", folder: null, found: { total: 2 } };
  expect(search.view).toMatchObject({ problem: null, status, list: everywhere });
});

test("somebody can choose to search only the folder", async () => {
  const ask = vi.fn(async (_id: number, query: string) => found(query, 1));
  const search = new Search({ search: ask, rows: async () => null, status: async () => status });
  await search.type("a", { folder: "C:\\School", everywhere: false });
  expect(ask).toHaveBeenLastCalledWith(expect.any(Number), "a", "C:\\School", false);
  expect(search.view.list?.folder).toBe("C:\\School");
  await search.type("ab");
  expect(ask).toHaveBeenLastCalledWith(expect.any(Number), "ab", "C:\\School", false);
});

test("rows further down come page by page, and only the ones that are needed", async () => {
  const total = 100_000;
  const rows = vi.fn(async (_id: number, _query: string, start: number, count: number) =>
    Array.from({ length: count }, (_, row) =>
      start + row === 777 ? null : item(`${start + row}`),
    ),
  );
  const search = new Search({
    search: async (_id, query) => found(query, total, "up_to_date", 2),
    rows,
    status: async () => status,
  });
  await search.type("a");
  await search.need(0, PAGE + 1);
  expect(rows).not.toHaveBeenCalled(); // they came with the answer
  expect(search.row(PAGE + 2)).toBeUndefined();

  // The app has added two rows, so the service counts two less
  await search.need(PAGE, PAGE + 30);
  expect(search.row(PAGE + 2)?.name).toBe("200");
  await search.need(770, 790);
  expect(search.row(779)).toBeNull();
  expect(rows.mock.calls.map(([, , start]) => start)).toEqual([200, 600]);

  // While one page is on its way only the last wish counts
  const wishes = [10_050, 30_050, 50_050, 70_050].map((row) => search.need(row, row + 20));
  await Promise.all(wishes);
  await vi.waitFor(() => expect(search.row(70_060)?.name).toBe("70058"));
  expect(rows).toHaveBeenCalledTimes(4);

  // Old pages are forgotten and come back when they are needed
  for (let page = 100; page < 140; page++) await search.need(page * PAGE, page * PAGE + 10);
  expect(search.row(PAGE + 2)).toBeUndefined();
  await search.need(PAGE + 2, PAGE + 3);
  expect(search.row(PAGE + 2)?.name).toBe("200");
});

test("the last rows can be ones that the app has found itself", async () => {
  const search = new Search({
    search: async (_id, query) => ({ ...found(query, 403), last: [item("x"), item("y")] }),
    rows: async (_id, _query, start) =>
      Array.from({ length: 201 }, (_, row) => item(`${start + row}`)),
    status: async () => status,
  });
  await search.type("a");
  await search.need(395, 402);
  expect([399, 400, 401, 402].map((row) => search.row(row)?.name)).toEqual([
    "399",
    "400",
    "x",
    "y",
  ]);
});

test("a list that the service has lost is made again", async () => {
  let lost = true;
  const ask = vi.fn(async (_id: number, query: string) => found(query, 1000));
  const search = new Search({
    search: ask,
    rows: async (_id, _query, start) => (lost ? null : [item(`${start}`)]),
    status: async () => status,
  });
  await search.type("a");
  await search.need(300, 310);
  await vi.waitFor(() => expect(ask).toHaveBeenCalledTimes(2));
  lost = false;
  await search.need(200, 210);
  expect(search.row(200)?.name).toBe("200");
});

test("the list has a heading for names and one for system folders", () => {
  const kinds = (total: number, system: number) => {
    const list = layout(total, system);
    const lines = Array.from({ length: list.lines }, (_, line) => list.at(line));
    for (let row = 0; row < list.rows; row++) {
      expect(list.at(list.lineOf(row))).toEqual({ is: "row", row });
    }
    return lines.map((line) => (line.is === "row" ? line.row : line.is));
  };
  expect(kinds(0, 0)).toEqual([]);
  expect(kinds(2, 0)).toEqual(["names", 0, 1]);
  expect(kinds(2, 2)).toEqual(["system", 0, 1]);
  expect(kinds(3, 1)).toEqual(["names", 0, 1, "system", 2]);

  const long = layout(1_500_000, 1_400_000);
  expect(long.at(100_001)).toEqual({ is: "system", files: 1_400_000 });
  expect(long.at(long.lines - 1)).toEqual({ is: "end" });
  expect(long.at(long.lines - 2)).toEqual({ is: "row", row: MOST_ROWS - 1 });
  // So many names before the system folders that their heading is never reached
  expect(layout(900_000, 100_000).lines).toBe(MOST_ROWS + 2);
  expect(MOST_ROWS * ROW + 3 * HEADING).toBeLessThan(2 ** 24);
});

test("the meter counts a key press until its own rows or newer ones are painted", () => {
  const meter = new Meter();
  expect(meter.result()).toBeNull();
  meter.pressed(100);
  meter.pressed(150); // the first search was dropped for this one
  meter.painted(180);
  expect(meter.result()).toEqual({ last: 30, most: 80, keys: 2 });
  for (let key = 0; key < 100; key++) {
    meter.pressed(1000);
    meter.painted(key < 5 ? 1200 : 1010);
  }
  expect(meter.result()).toEqual({ last: 10, most: 10, keys: 100 });
});

test("sizes and dates look the way each language writes them", () => {
  const now = () => new Date(2026, 11, 28, 12, 0);
  const [english, danish] = [speak("en", now), speak("da", now)];
  const seconds = (...when: [number, number, number, number, number]) =>
    new Date(...when).getTime() / 1000;
  expect([0, 999, 1000, 48_000, 1_258_291, 2 ** 40].map(english.size)).toEqual([
    "0 B",
    "999 B",
    "1 KB",
    "47 KB",
    "1.2 MB",
    "1 TB",
  ]);
  expect(danish.size(1_258_291)).toBe("1,2 MB");
  expect([english.number(2_205_138), danish.number(2_205_138)]).toEqual(["2,205,138", "2.205.138"]);
  expect(english.date(seconds(2026, 11, 28, 9, 5))).toBe("09:05");
  expect(english.date(seconds(2026, 4, 11, 9, 5))).toBe("11 May");
  expect(english.date(seconds(2024, 7, 19, 9, 5))).toBe("19 Aug 2024");
  expect(danish.date(seconds(2026, 4, 11, 9, 5))).toBe("11. maj");
  expect(english.date(0)).toBe("");
});
