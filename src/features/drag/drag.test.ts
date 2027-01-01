import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Dragged } from "../../lib/rust/Dragged";
import type { Items } from "../../lib/rust/Items";
import type { Landing } from "../../lib/rust/Landing";
import { Drag } from "./drag";

const ROWS: Items = { rows: { list: 1, ids: [4, 5], all: null } };
const SCALE = 1.5;

/** As much of an element as a drag needs: what it says itself, and what it is in. */
class FakeElement {
  readonly marks = new Set<string>();

  constructor(
    readonly name: string,
    readonly dataset: Record<string, string> = {},
    readonly parent: FakeElement | null = null,
  ) {}

  closest(selector: string): FakeElement | null {
    const fits = (one: string) =>
      one === this.name || Object.keys(this.dataset).some((key) => one === `[data-${key}]`);
    return selector.split(", ").some(fits) ? this : (this.parent?.closest(selector) ?? null);
  }
  setAttribute = (name: string) => this.marks.add(name);
  removeAttribute = (name: string) => this.marks.delete(name);
}

const pane = new FakeElement("section", { drop: "C:\\a" });
const file = new FakeElement("div", {}, pane);
const folder = new FakeElement("div", { drop: "C:\\a\\Økonomi" }, pane);
const tab = new FakeElement("div", { drop: "D:\\", tab: "7" });
const other = new FakeElement("div", { drop: "C:\\b", tab: "8" });
/** What is where, by its x. */
const places: Record<number, FakeElement> = { 10: file, 20: folder, 30: tab, 40: other };

/** A window and a page with these elements, and Rust that answers when a test lets it. */
function start() {
  const answers: (() => void)[] = [];
  const api = {
    startDrag: vi.fn(async (_: Items) => {}),
    aim: vi.fn((_: string | null) => new Promise<void>((done) => answers.push(done))),
  };
  const act = vi.fn();
  const openTab = vi.fn();
  const drag = new Drag(api, act, openTab);
  const answer = async () => {
    answers.shift()?.();
    await vi.advanceTimersByTimeAsync(0);
  };
  const over = (x: number, landing: Landing | null = null) =>
    drag.hear({ is: "over", x: x * SCALE, y: 5 * SCALE, files: 2, landing });
  const drop = (x: number, landing: Landing) =>
    drag.hear({ is: "dropped", x: x * SCALE, y: 5 * SCALE, landing });
  return { drag, api, act, openTab, answer, over, drop };
}

const into = (into: string, does: Landing["do"] = "move"): Landing => ({ do: does, into });
const mouse = (type: string, more: Partial<MouseEvent> = {}) =>
  window.dispatchEvent(
    Object.assign(new Event(type, { cancelable: true }), { clientX: 0, clientY: 0, ...more }),
  );
const pressOn = (target: FakeElement, button = 0) => ({
  button,
  clientX: 100,
  clientY: 100,
  target: target as unknown as EventTarget,
});

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("devicePixelRatio", SCALE);
  vi.stubGlobal("document", { elementFromPoint: (x: number) => places[x] ?? null });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  for (const element of [pane, folder, tab, other]) element.marks.clear();
});

test("a drag starts after more than 4 pixels", () => {
  const { drag, api } = start();
  const items = vi.fn(() => ROWS);
  drag.press(pressOn(file), items);
  mouse("mousemove", { clientX: 104, clientY: 100, buttons: 1 });
  expect(items).not.toHaveBeenCalled();
  mouse("mousemove", { clientX: 103, clientY: 103, buttons: 1 });
  mouse("mousemove", { clientX: 150, clientY: 103, buttons: 1 });
  expect(api.startDrag.mock.calls).toEqual([[ROWS]]);
});

test("a click, another button, and buttons and fields start nothing", () => {
  const { drag, api } = start();
  const far = { clientX: 200, clientY: 200, buttons: 1 };
  drag.press(pressOn(file), () => ROWS);
  mouse("mouseup");
  mouse("mousemove", far);
  // Let go where the page didn't hear of it
  drag.press(pressOn(file), () => ROWS);
  mouse("mousemove", { ...far, buttons: 0 });
  mouse("mousemove", far);
  drag.press(pressOn(file, 2), () => ROWS);
  mouse("mousemove", far);
  for (const name of ["button", "input"]) {
    const inside = new FakeElement("svg", {}, new FakeElement(name, {}, file));
    drag.press(pressOn(inside), () => ROWS);
    mouse("mousemove", far);
  }
  expect(api.startDrag).not.toHaveBeenCalled();
});

test("letting go after a drag isn't a click, and its keys do nothing else", async () => {
  const { drag, api } = start();
  let fail = () => {};
  api.startDrag.mockReturnValueOnce(
    new Promise((_, no) => {
      fail = no;
    }),
  );
  /** Whether anything in the window hears of it. */
  const arrives = (type: string, detail = 0) => {
    const event = Object.assign(new Event(type), { detail });
    const stop = vi.spyOn(event, "stopPropagation");
    window.dispatchEvent(event);
    return stop.mock.calls.length === 0;
  };
  drag.press(pressOn(file), () => ROWS);
  expect(arrives("keydown")).toBe(true);
  mouse("mousemove", { clientX: 200, clientY: 200, buttons: 1 });
  expect(arrives("keydown")).toBe(false);
  fail();
  await vi.advanceTimersByTimeAsync(0);
  expect(arrives("keydown")).toBe(true);
  expect(arrives("click", 1)).toBe(false);
  expect(arrives("click")).toBe(true); // Enter on a button
  mouse("mousedown");
  expect(arrives("click", 1)).toBe(true);
});

test("Rust hears which folder is under the pointer only when that changes", async () => {
  const { api, over, answer } = start();
  over(10);
  over(10);
  await answer();
  over(10, into("C:\\a"));
  expect(api.aim.mock.calls).toEqual([["C:\\a"]]);
  over(20);
  await answer();
  over(99);
  await answer();
  expect(api.aim.mock.calls).toEqual([["C:\\a"], ["C:\\a\\Økonomi"], [null]]);
});

test("a newer folder waits for the answer about the older one", async () => {
  const { api, over, answer } = start();
  over(10);
  over(20);
  over(30);
  expect(api.aim.mock.calls).toEqual([["C:\\a"]]);
  await answer();
  // The one in the middle doesn't matter any more
  expect(api.aim.mock.calls).toEqual([["C:\\a"], ["D:\\"]]);
  await answer();
  expect(api.aim).toHaveBeenCalledTimes(2);
});

test("the target is the folder that the answer is about", () => {
  const { drag, over } = start();
  over(10, into("C:\\a"));
  expect(drag.view).toEqual({ x: 10, y: 5, files: 2, landing: into("C:\\a") });
  expect([...pane.marks]).toEqual(["data-target"]);
  over(20, into("C:\\a")); // an answer for the folder before
  expect(drag.view.landing).toBeNull();
  expect([pane.marks.size, folder.marks.size]).toEqual([0, 0]);
  over(20, into("C:\\a\\Økonomi", "copy"));
  expect([pane.marks.size, folder.marks.size]).toEqual([0, 1]);
  over(99);
  expect(folder.marks.size).toBe(0);
});

test("a tab opens after files were held over it for 600 ms", () => {
  const { over, openTab } = start();
  over(30);
  vi.advanceTimersByTime(599);
  over(30, into("D:\\"));
  expect(openTab).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  expect(openTab.mock.calls).toEqual([[7]]);
  over(30, into("D:\\"));
  vi.advanceTimersByTime(5000);
  expect(openTab).toHaveBeenCalledTimes(1);
});

test("a tab stays closed when the files go on, go away or are dropped", () => {
  const { drag, over, drop, openTab } = start();
  over(30);
  vi.advanceTimersByTime(500);
  over(40);
  vi.advanceTimersByTime(500);
  over(10);
  vi.advanceTimersByTime(5000);
  over(30);
  drag.hear({ is: "left" });
  vi.advanceTimersByTime(5000);
  over(30, into("D:\\"));
  drop(30, into("D:\\"));
  vi.advanceTimersByTime(5000);
  expect(openTab).not.toHaveBeenCalled();
});

test("a drop goes to the folder that was shown", () => {
  const { drag, act, over, drop } = start();
  over(20, into("C:\\a\\Økonomi", "copy"));
  drop(20, into("C:\\a\\Økonomi", "copy"));
  const action = { do: "copy", items: "dropped", into: "C:\\a\\Økonomi" };
  expect(act.mock.calls).toEqual([[action]]);
  expect(drag.view.landing).toBeNull();
  expect(folder.marks.size).toBe(0);
});

test("a drop on anything that wasn't shown does nothing", () => {
  const { act, over, drop } = start();
  drop(10, into("C:\\a")); // nothing was shown at all
  over(10, into("C:\\a"));
  drop(20, into("C:\\a")); // the pointer is over another folder by now
  over(10, into("C:\\a"));
  drop(10, into("C:\\b"));
  over(10, into("C:\\a", "copy"));
  drop(10, into("C:\\a", "move"));
  expect(act).not.toHaveBeenCalled();
});

test("after Escape nothing is left, and the next files start again", async () => {
  const { drag, api, act, over, answer } = start();
  over(20, into("C:\\a\\Økonomi"));
  const left: Dragged = { is: "left" };
  drag.hear(left);
  expect(drag.view).toEqual({ x: 0, y: 0, files: 0, landing: null });
  expect(folder.marks.size).toBe(0);
  await answer();
  over(20);
  await answer();
  // Rust has forgotten the folder, so it must hear of it again
  expect(api.aim.mock.calls).toEqual([["C:\\a\\Økonomi"], ["C:\\a\\Økonomi"]]);
  expect(act).not.toHaveBeenCalled();
});
