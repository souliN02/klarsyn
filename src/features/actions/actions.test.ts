import { expect, test, vi } from "vitest";
import type { Action } from "../../lib/rust/Action";
import type { Job } from "../../lib/rust/Job";
import type { Question } from "../../lib/rust/Question";
import type { Reason } from "../../lib/rust/Reason";
import { en } from "../../locales/en";
import { BY_NAME, done, fakeRust, many } from "../browse/fakeRust";
import { areFiles, shortcut } from "../browse/keys";
import type { List, Naming } from "../browse/list";
import { Pane } from "../browse/pane";
import { isSelected, sizeOf } from "../browse/selection";
import { shownIn, Tabs } from "../tabs/tabs";
import { Actions } from "./actions";
import { commands, MOST_TO_OPEN } from "./commands";
import { menuFor, nextSorting } from "./menu";

const [A, B] = ["C:\\a", "C:\\b"] as const;

/** A window with one pane, or with two, and with two files in the first folder. */
async function start(folders: string[] = [A], more: Record<string, string[]> = {}) {
  const disk: Record<string, string[]> = { [A]: ["a.txt", "b.txt", "d.txt"], [B]: ["x"], ...more };
  const rust = fakeRust(disk);
  const saved = { tabs: [{ folders, active: 0 }], tab: 0 };
  const tabs = new Tabs(
    saved,
    (folder) => new Pane(rust.api, () => BY_NAME, folder),
    () => {},
  );
  await tabs.wake();
  const actions = new Actions(rust.api, tabs);
  const does = commands({ api: rust.api, tabs, actions, text: en, open: tabs.open });
  const { list } = tabs.pane;
  const other = shownIn(tabs.tab).at(-1)?.list as List;
  const said = () => tabs.pane.view.notice?.(en);
  const asked = () => rust.api.startAction.mock.calls.map(([action]) => action);
  return { ...rust, disk, tabs, actions, does, list, other, said, asked };
}

const selected = (list: List) => {
  const rows = Array.from({ length: list.view.rows }, (_, row) => list.row(row));
  return rows.flatMap((row) => (row && isSelected(list.view.selection, row.id) ? [row.name] : []));
};
const job = (stage: Job["stage"], id = 1, kind: Job["kind"] = "copy"): Job => ({ id, kind, stage });
const working = (files: number): Job["stage"] => ({
  is: "working",
  done: { files, bytes: 0 },
  all: { files: 9, bytes: 0 },
  name: "c",
});
const failure = (name: string, reason: "in_use" | "exists" | "bad_name", failures = 1) =>
  done({ failed: [{ name, reason }], failures });
const item = (path: string) => ({
  path,
  name: "b.txt",
  marks: [],
  is_folder: false,
  size: 1,
  modified: 1,
});
const sameName: Question = {
  about: "same_name",
  new: item(`${B}\\b.txt`),
  old: item(`${A}\\b.txt`),
  others: 2,
  can_replace: true,
};
const TO_B: Action = { do: "copy", items: { paths: [`${A}\\a.txt`] }, into: B };
/** Lets a test decide when Rust answers. */
function later<Answer>() {
  let answer: (answer: Answer) => void = () => {};
  const promise = new Promise<Answer>((done) => {
    answer = done;
  });
  return { promise, answer };
}

test("what is selected reaches Rust, also after Ctrl+A and when rows come later", async () => {
  const { list, does, asked, change } = await start();
  await does.recycle();
  expect(asked()).toEqual([]); // nothing was selected
  await list.select(0);
  await list.select(1, "toggle");
  await does.recycle();
  const [one, two] = [1, 2];
  const rows = { list: 1, ids: [one, two], all: null };
  expect(asked()).toEqual([{ do: "recycle", items: { rows } }]);
  expect([list.view.rows, selected(list)]).toEqual([1, []]);

  change(A, ["d.txt", "e.txt", "f.txt"]);
  await list.check();
  await list.selectAll();
  await list.select(1, "toggle");
  change(A, ["d.txt", "e.txt", "f.txt", "new.txt"]); // nobody has seen this one
  const [, unwanted] = [0, 1, 2].map((row) => list.row(row)?.id);
  await does.delete();
  expect(asked().at(-1)).toEqual({
    do: "delete",
    items: { rows: { list: 1, ids: [], all: { until: 5, except: [unwanted] } } },
  });
  expect(list.view.rows).toBe(2);
});

test("Ctrl+A and Delete right after it means all results, and never the next one", async () => {
  const { tabs, does, asked, disk } = await start([A], { [B]: many(450) });
  await tabs.pane.type("file");
  const { list } = tabs.pane;
  expect(selected(list)).toEqual(["file 00000"]);
  await does.recycle();
  // Another result isn't selected now, or the same key again would delete that too
  expect([disk[B]?.length, selected(list)]).toEqual([449, []]);
  await does.recycle();
  expect(disk[B]?.length).toBe(449);
  list.selectAll();
  await does.recycle();
  expect(asked().at(-1)).toMatchObject({ items: { rows: { ids: [], all: { except: [] } } } });
  expect(disk[B]).toEqual([]);
});

test("files go to the other pane and are selected there, with the cursor on the first", async () => {
  const { list, other, does, disk, tabs } = await start([A, B]);
  await list.select(1);
  await list.select(2, "range");
  await does.copy_across();
  expect([disk[A], disk[B]]).toEqual([
    ["a.txt", "b.txt", "d.txt"],
    ["b.txt", "d.txt", "x"],
  ]);
  expect([selected(other), other.current()?.name]).toEqual([["b.txt", "d.txt"], "b.txt"]);
  expect(selected(list)).toEqual(["b.txt", "d.txt"]); // what was copied stays selected
  await does.move_across();
  expect([disk[A], list.view.rows, selected(list)]).toEqual([["a.txt"], 1, []]);
  expect(tabs.pane.list).toBe(list);
});

test("the other pane must be there, and it must show a folder", async () => {
  const { tabs, list, does, said, asked } = await start();
  await list.select(0);
  await does.copy_across();
  expect(said()).toBe(en.needsTwoPanes);
  tabs.split();
  const [, other] = shownIn(tabs.tab);
  await other?.type("a");
  await does.move_across();
  expect([said(), asked()]).toEqual([en.otherHasNoFolder, []]);
  await other?.type("");
  await does.copy_across();
  expect([said(), asked().length]).toEqual([undefined, 1]);
  // It is still there, but nobody sees it
  tabs.unsplit();
  await does.copy_across();
  expect([said(), asked().length]).toEqual([en.needsTwoPanes, 1]);
});

test("copies in another folder don't change what is selected in the results", async () => {
  const { tabs, does, disk } = await start([A, B]);
  await tabs.pane.type("a.txt");
  const { list } = tabs.pane;
  await list.select(0);
  await does.copy_across();
  expect([disk[B], list.view.rows]).toEqual([["a.txt", "x"], 2]);
  expect([list.current()?.path, sizeOf(list.view.selection)]).toEqual([`${A}\\a.txt`, 1]);
});

test("new files aren't selected when somebody has selected something else meanwhile", async () => {
  const { api, list, actions, change } = await start();
  api.startAction.mockResolvedValueOnce(job(working(0)));
  const ends = [job(done({ made: [`${A}\\c.txt`] }))];
  await actions.start(TO_B);
  await list.select(2);
  change(A, ["a.txt", "b.txt", "c.txt", "d.txt"]);
  api.jobs.mockResolvedValueOnce(ends);
  await vi.waitFor(() => expect(actions.view.jobs).toEqual([]));
  await vi.waitFor(() => expect(list.view.rows).toBe(4));
  expect(selected(list)).toEqual(["d.txt"]);

  // And they are when nobody has, also in the order of the list
  api.startAction.mockResolvedValueOnce(job(working(0), 2));
  await actions.start(TO_B);
  change(A, ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
  const made = [`${A}\\e.txt`, `${A}\\b.txt`, `${B}\\a.txt`];
  api.jobs.mockResolvedValueOnce([job(done({ made }), 2)]);
  await vi.waitFor(() => expect(selected(list)).toEqual(["b.txt", "e.txt"]));
  expect(list.view.cursor).toBe(1);
});

test("a job is followed until it is done, and only a slow one is shown", async () => {
  vi.useFakeTimers();
  try {
    const { api, actions } = await start();
    api.startAction.mockResolvedValueOnce(job(working(1)));
    api.jobs.mockResolvedValue([job(working(4))]);
    await actions.start(TO_B);
    await vi.advanceTimersByTimeAsync(400);
    expect([actions.view.jobs, actions.view.slow]).toEqual([[job(working(4))], []]);
    await vi.advanceTimersByTimeAsync(300);
    expect(actions.view.slow).toEqual([job(working(4))]);
    api.jobs.mockResolvedValueOnce([job(done())]);
    await vi.advanceTimersByTimeAsync(100);
    expect(actions.view).toEqual({ jobs: [], slow: [], asked: null });
    api.jobs.mockClear();
    await vi.advanceTimersByTimeAsync(1000);
    expect(api.jobs).not.toHaveBeenCalled(); // nobody asks when there is nothing going on
  } finally {
    vi.useRealTimers();
  }
});

test("the time that a question waits for an answer doesn't make a job slow", async () => {
  vi.useFakeTimers();
  try {
    const { api, actions } = await start();
    const [looking, asking] = [job({ is: "looking" }), job({ is: "asking", question: sameName })];
    api.startAction.mockResolvedValueOnce(looking);
    api.jobs.mockResolvedValue([looking]);
    await actions.start(TO_B);
    await vi.advanceTimersByTimeAsync(700);
    expect(actions.view.slow).toEqual([looking]);
    api.jobs.mockResolvedValue([asking]);
    await vi.advanceTimersByTimeAsync(100);
    expect([actions.view.slow, actions.view.asked?.job]).toEqual([[], 1]);
    await vi.advanceTimersByTimeAsync(2000);
    api.jobs.mockResolvedValue([job(working(1))]);
    await actions.answer(1, "replace");
    await vi.advanceTimersByTimeAsync(300);
    expect([actions.view.jobs.length, actions.view.slow]).toEqual([1, []]);
    await vi.advanceTimersByTimeAsync(400);
    expect(actions.view.slow.length).toBe(1);
  } finally {
    vi.useRealTimers();
  }
});

test("a job that ends before the window has its number is told too", async () => {
  const { api, actions, said } = await start();
  api.startAction.mockResolvedValueOnce(job(working(1)));
  api.jobs.mockResolvedValue([job(working(1))]);
  await actions.start(TO_B);
  const number = later<Job>();
  api.startAction.mockReturnValueOnce(number.promise);
  const starting = actions.start(TO_B);
  api.jobs.mockClear();
  // Rust says this only once
  api.jobs.mockResolvedValueOnce([job(working(1)), job(failure("z.txt", "in_use"), 2)]);
  await vi.waitFor(() => expect(api.jobs).toHaveBeenCalled());
  number.answer(job(working(0), 2));
  await starting;
  await vi.waitFor(() => expect(said()).toContain("z.txt"));
  expect(actions.view.jobs.map(({ id }) => id)).toEqual([1]);
});

test("a job that Rust has forgotten goes away, but not one that it can't know yet", async () => {
  const { api, actions } = await start();
  api.startAction.mockResolvedValueOnce(job(working(1)));
  const old = later<Job[]>();
  api.jobs.mockReturnValueOnce(old.promise);
  await actions.start(TO_B);
  await vi.waitFor(() => expect(api.jobs).toHaveBeenCalledTimes(1));
  api.startAction.mockResolvedValueOnce(job(working(2), 2));
  await actions.start(TO_B);
  api.jobs.mockResolvedValue([job(working(3), 2)]);
  old.answer([]); // from before the second one
  await vi.waitFor(() => expect(actions.view.jobs).toEqual([job(working(2), 2)]));
  await vi.waitFor(() => expect(actions.view.jobs).toEqual([job(working(3), 2)]));
  api.jobs.mockResolvedValue([]);
  await vi.waitFor(() => expect(actions.view.jobs).toEqual([]));
});

test("an old answer never brings a question back", async () => {
  const { api, actions } = await start();
  api.startAction.mockResolvedValueOnce(job({ is: "asking", question: sameName }));
  const old = later<Job[]>();
  api.jobs.mockReturnValueOnce(old.promise);
  await actions.start(TO_B);
  expect(actions.view.asked).toEqual({ job: 1, question: sameName });
  await vi.waitFor(() => expect(api.jobs).toHaveBeenCalledTimes(1)); // this one is slow

  api.jobs.mockResolvedValue([job(working(1))]);
  await actions.answer(1, "keep_both", true);
  expect(api.answerJob).toHaveBeenCalledWith(1, "keep_both", true);
  expect(actions.view.asked).toBeNull();
  old.answer([job({ is: "asking", question: sameName })]);
  await old.promise;
  await new Promise((done) => setTimeout(done));
  expect([actions.view.asked, actions.view.jobs]).toEqual([null, [job(working(1))]]);

  // But what an old answer says about the end counts, because Rust says that only once
  const last = later<Job[]>();
  api.jobs.mockClear();
  api.jobs.mockReturnValueOnce(last.promise);
  await vi.waitFor(() => expect(api.jobs).toHaveBeenCalled());
  await actions.stop(1);
  expect(actions.view.jobs.length).toBe(1);
  last.answer([job(done())]);
  await vi.waitFor(() => expect(actions.view.jobs).toEqual([]));
});

test("a question gets one answer, and the next one waits until somebody has seen it", async () => {
  const { api, actions } = await start();
  const second: Question = { ...sameName, others: 1 };
  api.startAction.mockResolvedValueOnce(job({ is: "asking", question: sameName }));
  await actions.start(TO_B);
  const next = later<Job[]>();
  api.jobs.mockReturnValue(next.promise);
  actions.answer(1, "replace");
  actions.answer(1, "replace"); // somebody has clicked twice
  next.answer([job({ is: "asking", question: second })]);
  await vi.waitFor(() => expect(actions.view.asked?.question).toBe(second));
  expect(api.answerJob).toHaveBeenCalledTimes(1);
  // Escape closes the question at once, and it stays closed until the job has ended
  actions.stop(1);
  expect([actions.view.asked, actions.view.jobs.length]).toEqual([null, 1]);
  expect(api.stopJob).toHaveBeenCalledWith(1);
});

test("a second click gives no second answer, whatever Rust was asked before the first", async () => {
  for (const isLate of [false, true]) {
    const { api, actions } = await start();
    const asking = job({ is: "asking", question: sameName });
    const [before, answering, after] = [later<Job[]>(), later<void>(), later<Job[]>()];
    api.startAction.mockResolvedValueOnce(asking);
    api.jobs.mockReturnValueOnce(before.promise).mockReturnValue(after.promise);
    api.answerJob.mockReturnValueOnce(answering.promise);
    await actions.start(TO_B);
    await vi.waitFor(() => expect(api.jobs).toHaveBeenCalledTimes(1));
    actions.answer(1, "replace");
    if (isLate) {
      answering.answer();
      await vi.waitFor(() => expect(api.jobs).toHaveBeenCalledTimes(2));
    }
    before.answer([asking]);
    await new Promise((done) => setTimeout(done));
    actions.answer(1, "replace");
    expect(api.answerJob).toHaveBeenCalledTimes(1);
  }
});

test("a reason without a name is about the folder, or about the whole action", async () => {
  const { api, actions, said } = await start();
  const tell = async (reason: Reason) => {
    const failed = [{ name: "", reason }];
    api.startAction.mockResolvedValueOnce(job(done({ failed, failures: 1 })));
    await actions.start(TO_B);
    return said();
  };
  expect(await tell("gone")).toBe(en.goneFolder);
  expect(await tell("not_on_disk")).toBe(en.reasons.not_on_disk);
});

test("what couldn't be done is told, with the reason and how many others there were", async () => {
  const { api, does, list, said } = await start();
  await list.select(1);
  api.startAction.mockResolvedValueOnce(job(failure("b.txt", "in_use", 3), 1, "recycle"));
  await does.recycle();
  expect(said()).toBe(
    `"b.txt" wasn't deleted. Another program has it open. Close it there and try again. 2 others were left out too.`,
  );
  await does.undo(); // the next action takes the message away
  expect(said()).toBeUndefined();
  api.startAction.mockRejectedValueOnce("No.");
  await does.undo();
  expect(said()).toBe(en.windowsSays("No."));
});

test("a job that was stopped says what is left of it, but not when nothing was done", async () => {
  const { api, actions, said } = await start();
  const wasStopped = done({ was_stopped: true, can_undo: true });
  const stop = async (
    stage: Job["stage"],
    outcome = done({ was_stopped: true }),
    kind: Job["kind"] = "copy",
  ) => {
    api.startAction.mockResolvedValueOnce(job(stage, 1, kind));
    await actions.start(TO_B);
    api.jobs.mockResolvedValueOnce([job(outcome, 1, kind)]);
    await actions.stop(1);
    await vi.waitFor(() => expect(actions.view.jobs).toEqual([]));
    return said();
  };
  expect(await stop({ is: "asking", question: sameName })).toBeUndefined();
  expect(await stop({ is: "looking" })).toBeUndefined();
  expect(await stop(working(3), wasStopped)).toBe(en.stopped.copy);
  expect(await stop(working(3))).toBe(en.stoppedBefore);
  // Some can be gone for good, and nothing brings those back
  expect(await stop(working(3), undefined, "delete")).toBe(en.stopped.delete);
});

test("a new folder gets its name right away, and then it is selected under that", async () => {
  const { does, list, actions, disk } = await start();
  await does.new_folder();
  expect(list.view.naming).toMatchObject({ typed: en.nameOfFolder, state: "typing" });
  expect(selected(list)).toEqual([en.nameOfFolder]);
  list.changeNaming({ typed: " c ", state: "typing" });
  await actions.saveName(list);
  expect([disk[A], list.view.naming]).toEqual([["a.txt", "b.txt", "c", "d.txt"], null]);
  expect([selected(list), list.view.cursor, list.view.reveal]).toEqual([["c"], 2, { row: 2 }]);
});

test("with the same folder in both panes, a new one gets its name where it was made", async () => {
  const { does, list, other } = await start([A, A]);
  await does.new_folder();
  expect([list.view.naming !== null, other.view.naming]).toEqual([true, null]);
  expect(selected(other)).toEqual([en.nameOfFolder]);
});

test("a name that is the same or empty changes nothing", async () => {
  const { does, list, actions, asked } = await start();
  await does.rename();
  expect(list.view.naming).toBeNull(); // nothing was selected
  await list.select(1);
  for (const typed of ["b.txt", " b.txt", "", "  "]) {
    await does.rename();
    expect(list.view.naming?.typed).toBe("b.txt");
    list.changeNaming({ typed });
    await actions.saveName(list);
    expect(list.view.naming).toBeNull();
  }
  expect(asked()).toEqual([]);
  // The cursor alone is not enough, because nothing shows that this file is meant
  await list.select(0, "move");
  await does.rename();
  expect(list.view.naming).toBeNull();
});

test("a name with a space in front keeps it as long as nobody changes it", async () => {
  const { does, list, actions, asked } = await start([B], { [B]: [" x.txt"] });
  await list.select(0);
  await does.rename();
  await actions.saveName(list);
  expect([list.view.naming, asked()]).toEqual([null, []]);
});

test("what is typed stays when the folder changes, and goes when the file goes", async () => {
  const { does, list, change } = await start();
  await list.select(1);
  await does.rename();
  list.changeNaming({ typed: "better.txt" });
  change(A, ["0", "1", "a.txt", "b.txt", "d.txt"]);
  await list.check();
  const naming: Partial<Naming> = { path: `${A}\\b.txt`, typed: "better.txt", state: "typing" };
  expect([list.view.naming, list.view.cursor]).toEqual([expect.objectContaining(naming), 3]);
  change(A, ["0", "1", "a.txt", "d.txt"]);
  await list.check();
  expect(list.view.naming).toBeNull();
});

test("a name that can't be used stays in its field, and the pane says why", async () => {
  const { api, does, list, actions, said } = await start();
  const save = () => {
    list.changeNaming({ typed: "a.txt", state: "typing" });
    api.startAction.mockResolvedValueOnce(job(failure("b.txt", "exists"), 1, "rename"));
    return actions.saveName(list);
  };
  await list.select(1);
  await does.rename();
  await save();
  expect(list.view.naming).toMatchObject({ typed: "a.txt", state: "refused" });
  expect(said()).toBe(`"b.txt" wasn't renamed. ${en.reasons.exists}`);
  list.stopNaming();

  // Whoever has gone on to another file keeps that one
  await does.rename();
  const saving = save();
  await list.select(2);
  await saving;
  expect([list.view.naming, selected(list)]).toEqual([null, ["d.txt"]]);
  expect(said()).toBe(`"b.txt" wasn't renamed. ${en.reasons.exists}`);

  // When Rust doesn't answer at all, the field doesn't stay there and wait
  await does.rename();
  list.changeNaming({ typed: "z.txt" });
  api.startAction.mockRejectedValueOnce("No.");
  await actions.saveName(list);
  expect([list.view.naming, said()]).toEqual([null, en.windowsSays("No.")]);
});

test("a name is saved also when somebody goes to another tab with it", async () => {
  const { api, tabs, does, list, actions, disk, said } = await start();
  const leave = async (typed: string) => {
    await list.select(1);
    await does.rename();
    list.changeNaming({ typed });
    const { naming } = list.view;
    const left = performance.now();
    await tabs.add(B);
    await actions.saveName(list, left, naming ?? undefined);
  };
  await leave("better.txt");
  expect([disk[A], list.view.naming]).toEqual([["a.txt", "better.txt", "d.txt"], null]);
  tabs.step(-1);
  await list.check();
  // Nobody sees that field any more, so it doesn't open again
  api.startAction.mockResolvedValueOnce(job(failure("better.txt", "exists"), 1, "rename"));
  await leave("a.txt");
  expect([list.view.naming, said()]).toEqual([
    null,
    `"better.txt" wasn't renamed. ${en.reasons.exists}`,
  ]);
});

test("a click that ends the typing decides what is selected, and not the new name", async () => {
  const { does, list, actions } = await start();
  await list.select(0);
  await does.rename();
  list.changeNaming({ typed: "z.txt" });
  const left = performance.now();
  await list.select(1);
  await actions.saveName(list, left);
  expect([list.view.rows, selected(list)]).toEqual([3, ["b.txt"]]);
});

test("a file in the results is found under its new name, also when the index is late", async () => {
  const { tabs, does, actions, api } = await start([A], { [B]: ["old bud", "new bud"] });
  await tabs.pane.type("old");
  await tabs.pane.type("bud");
  const { list } = tabs.pane;
  await list.select(0);
  await does.rename();
  list.changeNaming({ typed: "bud" });
  const { checkList } = api;
  let checks = 0;
  api.checkList = async (...asked) => {
    checks += 1;
    return checks < 3 ? null : checkList(...asked);
  };
  await actions.saveName(list);
  expect([list.current()?.path, selected(list)]).toEqual([`${B}\\bud`, ["bud"]]);
});

test("a result that gets the name of another one is the only one that is selected", async () => {
  const { tabs, does, actions } = await start([A], { [A]: ["old bud"], [B]: ["bud"] });
  await tabs.pane.type("bud");
  const { list } = tabs.pane;
  await list.select(0);
  await does.rename();
  list.changeNaming({ typed: "bud" });
  await actions.saveName(list);
  expect([list.current()?.path, sizeOf(list.view.selection)]).toEqual([`${A}\\bud`, 1]);
});

test("in results there is no folder to put anything in", async () => {
  const { tabs, does, said, asked, api } = await start();
  await tabs.pane.type("a");
  for (const command of ["paste", "new_folder", "new_file", "terminal", "code"] as const) {
    tabs.pane.tell(null);
    await does[command]();
    expect(said()).toBe(en.noFolder);
  }
  expect([asked(), api.openTerminal.mock.calls]).toEqual([[], []]);
  await tabs.pane.type("");
  await does.paste();
  expect(asked()).toEqual([{ do: "paste", into: A }]);
  api.canPaste.mockResolvedValueOnce(false);
  await does.paste();
  expect([said(), asked().length]).toEqual([en.nothingToPaste, 1]);
  api.openTerminal.mockRejectedValueOnce({ refused: "No." });
  await does.terminal();
  expect([api.openTerminal.mock.lastCall, said()]).toEqual([[A], en.refused("a", "No.")]);
});

test("the clipboard gets what is selected, and says when another program has it", async () => {
  const { api, list, does, said } = await start();
  await does.copy();
  expect(api.putOnClipboard).not.toHaveBeenCalled();
  await list.select(1);
  const items = { rows: { list: 1, ids: [list.row(1)?.id], all: null } };
  await does.copy();
  await does.cut();
  await does.copy_path();
  expect(api.putOnClipboard.mock.calls).toEqual([
    [items, false],
    [items, true],
  ]);
  expect(api.copyPaths).toHaveBeenCalledWith(items);
  api.putOnClipboard.mockRejectedValueOnce("busy");
  await does.copy();
  expect(said()).toBe(en.clipboardBusy);
  // What was cut is dimmed at once, and not only at the next look
  const look = vi.spyOn(api, "checkList");
  await does.cut();
  expect(look).toHaveBeenCalled();
});

test("Enter opens everything that is selected, but not too much", async () => {
  const names = many(MOST_TO_OPEN + 1);
  const { api, tabs, does, said } = await start([B], { [B]: ["dir", ...names], [`${B}\\dir`]: [] });
  const { list } = tabs.pane;
  await list.select(1);
  await list.select(3, "range");
  api.open.mockRejectedValueOnce("gone");
  await does.open();
  expect(api.open.mock.calls).toEqual(names.slice(0, 3).map((name) => [`${B}\\${name}`]));
  expect(said()).toBe(en.gone("file 00000")); // also when the ones after it were opened
  api.open.mockClear();

  await list.selectAll();
  await does.open();
  expect([said(), api.open.mock.calls.length, tabs.view.tabs.length]).toEqual([
    en.tooManyToOpen(MOST_TO_OPEN),
    0,
    1,
  ]);
  await list.select(1);
  await list.select(MOST_TO_OPEN, "range");
  await does.open();
  expect([said(), api.open.mock.calls.length]).toEqual([undefined, MOST_TO_OPEN]);
  api.open.mockClear();
  // Folders come in new tabs, after the files
  await list.select(0);
  await list.select(1, "toggle");
  await does.open();
  expect([api.open.mock.calls.length, tabs.view.tabs.length]).toEqual([1, 2]);
  expect(tabs.pane.view.step.folder).toBe(`${B}\\dir`);
});

test("some things work with one file only, or with the folder when nothing is selected", async () => {
  const { api, list, does, said } = await start();
  await does.properties();
  await list.select(1);
  await does.properties();
  await does.open_with();
  expect(api.showProperties.mock.calls).toEqual([[A], [`${A}\\b.txt`]]);
  expect(api.openWith.mock.calls).toEqual([[`${A}\\b.txt`]]);
  await list.selectAll();
  for (const command of ["properties", "open_with", "rename"] as const) {
    await does[command]();
    expect(said()).toBe(en.oneAtATime);
  }
  expect([list.view.naming, api.showProperties.mock.calls.length]).toEqual([null, 2]);
});

test("the keys for files never work on a file while somebody is in a text field", () => {
  const press = (chord: string, isInField = false) => {
    const held = chord.split("+");
    const key = held.pop() ?? "";
    const [ctrlKey, shiftKey, altKey] = ["ctrl", "shift", "alt"].map((name) => held.includes(name));
    const event = { key, ctrlKey: !!ctrlKey, shiftKey: !!shiftKey, altKey: !!altKey };
    return shortcut(event, isInField);
  };
  const forText = {
    Delete: "recycle",
    "shift+Delete": "delete",
    "ctrl+z": "undo",
    "ctrl+c": "copy",
    "ctrl+x": "cut",
    "ctrl+v": "paste",
  };
  for (const [chord, command] of Object.entries(forText)) {
    expect([press(chord), press(chord, true)]).toEqual([command, undefined]);
  }
  const always = {
    F2: "rename",
    F7: "copy_across",
    F8: "move_across",
    "ctrl+shift+C": "copy_path",
    "ctrl+shift+N": "new_folder",
    "alt+Enter": "properties",
  };
  for (const [chord, command] of Object.entries(always)) {
    expect([press(chord), press(chord, true)]).toEqual([command, command]);
  }
  // Ctrl and Alt together is AltGr
  for (const key of ["Delete", "z", "c", "x", "v", "F2", "F7", "Enter"]) {
    expect(press(`ctrl+alt+${key}`)).toBeUndefined();
  }
  expect([
    areFiles(["Files"]),
    areFiles(["text/plain"]),
    areFiles(["text/plain", "Files"]),
  ]).toEqual([true, false, false]);
});

test("the menu has what fits to the files, the folder or the results", async () => {
  const { tabs, list } = await start([A], { [A]: ["dir", "a.txt"], [`${A}\\dir`]: [] });
  const menu = (of: List, hasCode = true) =>
    menuFor(of.view, of.current(), hasCode).map((group) =>
      group.map((choice) => ("does" in choice ? choice.does : choice.sortsBy)),
    );
  const clipboard = ["cut", "copy", "copy_path"];
  const onFolder = [
    ["new_folder", "new_file", "paste"],
    ["name", "modified", "size"],
    ["terminal", "code"],
    ["properties"],
  ];
  expect(menu(list)).toEqual(onFolder);
  expect(menu(list, false)[2]).toEqual(["terminal"]);

  list.point(0);
  expect(menu(list)).toEqual([
    ["open", "open_in_tab", "open_beside"],
    clipboard,
    ["rename", "recycle"],
    ["properties"],
  ]);
  list.point(1);
  expect(selected(list)).toEqual(["a.txt"]);
  expect(menu(list)[0]).toEqual(["open", "open_with"]);
  await list.selectAll();
  list.point(0); // it is a part of the selection, so all of it stays
  expect(sizeOf(list.view.selection)).toBe(2);
  expect(menu(list)).toEqual([["open"], clipboard, ["recycle"]]);

  await tabs.pane.type("a.txt");
  const { results } = tabs.pane;
  results.point(0);
  expect(menuFor(results.view, results.current(), true)[0]).toEqual([
    { does: "open" },
    { does: "open_with" },
    { does: "show_in_folder", hasNoKey: false },
  ]);
  await tabs.pane.type("dir");
  // Ctrl+Enter opens a folder in a new tab, so that key doesn't belong to this line
  expect(menuFor(results.view, results.current(), true)[0]).toEqual([
    { does: "open" },
    { does: "open_in_tab" },
    { does: "open_beside" },
    { does: "show_in_folder", hasNoKey: true },
  ]);
  results.selectNothing();
  expect(menu(results)).toEqual([["name", "modified", "size"]]);
});

test("a right-click on the first result means that file, whatever comes meanwhile", async () => {
  const { tabs, change, does, asked } = await start([A], { [B]: ["bud 1", "bud 2"] });
  await tabs.pane.type("bud");
  const { list } = tabs.pane;
  list.point(0);
  change(B, ["bud 2"]);
  await list.check();
  await does.recycle();
  expect([selected(list), asked()]).toEqual([[], []]);
});

test("the menu sorts like the names of the columns", async () => {
  const { tabs, list } = await start();
  expect(nextSorting(list.view, "name")).toEqual({ by: "name", descending: true });
  expect(nextSorting(list.view, "size")).toEqual({ by: "size", descending: true });
  await tabs.pane.type("a");
  const { results } = tabs.pane;
  const by = [];
  for (let click = 0; click < 3; click++) {
    const sorting = nextSorting(results.view, "size");
    by.push([sorting.by, sorting.descending]);
    await tabs.pane.sort(sorting);
  }
  expect(by).toEqual([
    ["size", true],
    ["size", false],
    ["best", false],
  ]);
});

// Found while comparing with sections 11 and 12

test("everything that was left out is named, and not only the first", async () => {
  const { api, actions, said } = await start();
  const tell = async (failures: number) => {
    const failed = [
      { name: "a.txt", reason: "in_use" as const },
      { name: "b.txt", reason: { refused: "No." } },
    ];
    api.startAction.mockResolvedValueOnce(job(done({ failed, failures })));
    await actions.start(TO_B);
    return said()?.split("\n");
  };
  const first = `"a.txt" wasn't copied. ${en.reasons.in_use}`;
  const second = `b.txt: ${en.windowsSays("No.")}`;
  expect(await tell(2)).toEqual([`${first} ${en.othersFailed(1)}`, second]);
  // Rust only names the first hundred
  expect(await tell(5)).toEqual([`${first} ${en.othersFailed(4)}`, second, en.andMore(3)]);
});

test("Ctrl+Enter never opens files from the results, also not several", async () => {
  const { api, tabs, does, said } = await start();
  await tabs.pane.type(".txt");
  const { list } = tabs.pane;
  await list.select(0);
  await does.open_in_tab();
  expect(api.open).not.toHaveBeenCalled(); // one is shown in its folder
  await tabs.pane.back();
  await tabs.pane.list.selectAll();
  await does.open_in_tab();
  expect([api.open.mock.calls, said()]).toEqual([[], en.oneAtATime]);
  await does.open();
  expect(api.open.mock.calls.length).toBe(3);
});
