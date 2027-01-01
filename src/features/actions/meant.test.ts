import { expect, test, vi } from "vitest";
import type { Entry } from "../../lib/rust/Entry";
import type { Job } from "../../lib/rust/Job";
import type { Opened } from "../../lib/rust/Opened";
import type { Overview } from "../../lib/rust/Overview";
import type { Question } from "../../lib/rust/Question";
import { en } from "../../locales/en";
import { BY_NAME, done, fakeRust, many } from "../browse/fakeRust";
import { shortcut } from "../browse/keys";
import type { List } from "../browse/list";
import { Pane } from "../browse/pane";
import { isSelected } from "../browse/selection";
import { Tabs } from "../tabs/tabs";
import { Actions } from "./actions";
import { commands } from "./commands";

// What a key or a button does must be what somebody saw when they pressed it

const [A, B] = ["C:\\a", "C:\\b"] as const;

async function start(folders: string[], disk: Record<string, string[]>) {
  const rust = fakeRust(disk);
  const tabs = new Tabs(
    { tabs: [{ folders, active: 0 }], tab: 0 },
    (folder) => new Pane(rust.api, () => BY_NAME, folder),
    () => {},
  );
  await tabs.wake();
  const actions = new Actions(rust.api, tabs);
  const open = vi.fn(async (_entry: Entry) => {});
  const does = commands({ api: rust.api, tabs, actions, text: en, open });
  const said = () => tabs.pane.view.notice?.(en) ?? "";
  return { ...rust, disk, tabs, actions, does, open, said };
}

const selected = (list: List) => {
  const rows = Array.from({ length: list.view.rows }, (_, row) => list.row(row));
  return rows.flatMap((row) => (row && isSelected(list.view.selection, row.id) ? [row.name] : []));
};
function later<Answer>() {
  let answer: (answer: Answer) => void = () => {};
  const promise = new Promise<Answer>((done) => {
    answer = done;
  });
  return { promise, answer };
}
const job = (stage: Job["stage"], id = 1, kind: Job["kind"] = "copy"): Job => ({ id, kind, stage });
const working: Job["stage"] = {
  is: "working",
  done: { files: 0, bytes: 5 },
  all: { files: 1, bytes: 9 },
  name: "film.mkv",
};
const forGood = (name: string): Question => ({
  about: "for_good",
  all: { files: 1, bytes: 1 },
  names: [name],
  why: "wanted",
});
const press = (key: string) => ({
  key,
  ctrlKey: false,
  shiftKey: false,
  altKey: false,
  timeStamp: 0,
});

test("Ctrl+A and Delete never mean the results of a search that was typed after them", async () => {
  const wanted = many(450, "old");
  const { api, tabs, does, disk } = await start([A], {
    [A]: [],
    [B]: [...wanted, "tax 1", "tax 2"],
  });
  await tabs.pane.type("old");
  const { list } = tabs.pane;
  // The other 250 results take a moment
  const { checkList } = api;
  const rest = later<Overview | null>();
  api.checkList = () => rest.promise;
  list.selectAll();
  const deleting = does.recycle();
  await tabs.pane.type("tax");
  api.checkList = checkList;
  rest.answer(null);
  await deleting;
  expect(disk[B]).toContain("tax 1");
  expect(disk[B]).toContain("tax 2");
  // Not even for a list that isn't there any more
  expect(api.startAction).not.toHaveBeenCalled();
});

test("Ctrl+A doesn't select the results of a search that was typed after it", async () => {
  const { api, tabs } = await start([A], { [A]: [], [B]: [...many(450, "old"), "tax 1", "tax 2"] });
  await tabs.pane.type("old");
  const { list } = tabs.pane;
  const { checkList } = api;
  const rest = later<Overview | null>();
  api.checkList = () => rest.promise;
  const selecting = list.selectAll();
  await tabs.pane.type("tax");
  api.checkList = checkList;
  rest.answer(null);
  await selecting;
  expect(selected(list)).toEqual(["tax 1"]); // the best one, as after every search
});

test("a question isn't replaced by one from another job before it has an answer", async () => {
  const { api, actions } = await start([A], { [A]: ["a", "b"] });
  const [slow, quick] = [1, 2];
  api.jobs.mockResolvedValue([]);
  api.startAction.mockResolvedValueOnce(job({ is: "looking" }, slow, "recycle"));
  api.jobs.mockResolvedValue([job({ is: "looking" }, slow, "recycle")]);
  await actions.start({ do: "recycle", items: { paths: [`${A}\\a`] } });
  const asking = job({ is: "asking", question: forGood("b") }, quick, "delete");
  api.startAction.mockResolvedValueOnce(asking);
  api.jobs.mockResolvedValue([job({ is: "looking" }, slow, "recycle"), asking]);
  await actions.start({ do: "delete", items: { paths: [`${A}\\b`] } });
  expect(actions.view.asked?.job).toBe(quick); // somebody reads this one, with the mouse on "Delete"

  const other = job({ is: "asking", question: forGood("a") }, slow, "recycle");
  api.jobs.mockResolvedValue([other, asking]);
  await vi.waitFor(() =>
    expect(actions.view.jobs.every(({ stage }) => stage.is === "asking")).toBe(true),
  );
  expect(actions.view.asked?.job).toBe(quick);
  api.jobs.mockResolvedValue([]);
});

test("a stop before the first file was copied or moved promises nothing about Ctrl+Z", async () => {
  const { api, actions, said } = await start([A], { [A]: ["film.mkv"] });
  for (const kind of ["copy", "move"] as const) {
    api.startAction.mockResolvedValueOnce(job(working, 1, kind));
    await actions.start({ do: kind, items: { paths: [`${A}\\film.mkv`] }, into: B });
    api.jobs.mockResolvedValueOnce([job(done({ was_stopped: true, made: [] }), 1, kind)]);
    await actions.stop(1);
    await vi.waitFor(() => expect(actions.view.jobs).toEqual([]));
    // Nothing of this job can be undone, so Ctrl+Z takes back whatever was done before it
    expect(said()).not.toContain("Ctrl+Z");
  }
});

test("the keys for files wait for the results of what was typed, as Enter does", async () => {
  const { api, tabs, does, asked, disk } = await start([A, B], {
    [A]: ["a.txt", "tax.pdf"],
    [B]: [],
  }).then((window) => ({
    ...window,
    asked: () => window.api.startAction.mock.calls.map(([action]) => action),
  }));
  await tabs.pane.list.select(0);
  const { openSearch } = api;
  const answer = later<void>();
  api.openSearch = vi.fn(async (...question: Parameters<typeof openSearch>) => {
    await answer.promise;
    return openSearch(...question) as Promise<Opened | null>;
  });
  const typing = tabs.pane.type("tax");
  expect(shortcut(press("F8"), true)).toBe("move_across"); // it works in the search field
  const moving = does.move_across();
  await new Promise((done) => setTimeout(done));
  answer.answer();
  await Promise.all([typing, moving]);
  expect(asked().length).toBe(1);
  expect([disk[A], disk[B]]).toEqual([["a.txt"], ["tax.pdf"]]);
});

test("the menu from the keyboard keeps its files when a copy ends, as the one from the mouse", async () => {
  for (const isByMouse of [true, false]) {
    const { api, tabs, actions, does, change, disk } = await start([A], { [A]: ["a.txt"] });
    const { list } = tabs.pane;
    await list.select(0);
    api.startAction.mockResolvedValueOnce(job(working));
    api.jobs.mockResolvedValue([job(working)]);
    await actions.start({ do: "paste", into: A });
    // As PaneView does it after a right-click, and after the menu key
    if (isByMouse) list.point(0);
    else list.keepSelection();
    change(A, ["a.txt", "new.txt"]);
    api.jobs.mockResolvedValueOnce([job(done({ made: [`${A}\\new.txt`] }))]);
    await vi.waitFor(() => expect(actions.view.jobs).toEqual([]));
    await new Promise((done) => setTimeout(done, 20));
    await does.recycle(); // "Delete" in the menu that was opened for a.txt
    expect([isByMouse, disk[A]]).toEqual([isByMouse, ["new.txt"]]);
  }
});

test("the menu opens the file that it was opened for", async () => {
  const { tabs, does, open } = await start([A], { [A]: ["a.txt", "b.txt"] });
  const { list } = tabs.pane;
  await list.select(0);
  await list.select(1, "toggle");
  await list.select(1, "toggle"); // b.txt isn't wanted after all
  list.point(0);
  expect(selected(list)).toEqual(["a.txt"]);
  await does.open();
  expect(open.mock.calls.map(([entry]) => entry.name)).toEqual(["a.txt"]);
});

test("a name that is being saved already isn't saved a second time by the field it leaves", async () => {
  const { api, tabs, does, actions, said } = await start([A], { [A]: ["a.txt"] });
  const { list } = tabs.pane;
  await list.select(0);
  await does.rename();
  list.changeNaming({ typed: "b.txt" });
  const { naming } = list.view; // what the field was drawn with
  api.startAction.mockClear();
  // Ctrl+F: App.onKey saves, and then the search field takes the keys, so NameField.onBlur saves too
  const saving = actions.saveName(list);
  const again = actions.saveName(list, performance.now(), naming ?? undefined);
  await Promise.all([saving, again]);
  expect(api.startAction).toHaveBeenCalledTimes(1);
  expect(said()).toBe("");
});
