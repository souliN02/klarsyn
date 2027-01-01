import { expect, test, vi } from "vitest";
import type { Entry } from "../../lib/rust/Entry";
import type { Settings } from "../../lib/rust/Settings";
import { BY_NAME, fakeRust } from "../browse/fakeRust";
import { Pane } from "../browse/pane";
import { shownIn, Tabs } from "./tabs";

type Saved = Pick<Settings, "tabs" | "tab">;

const one = (folder: string) => ({ folders: [folder], active: 0 });
const [A, B, C] = ["C:\\a", "C:\\b", "C:\\c"] as const;

async function start(saved: Saved = { tabs: [one(A)], tab: 0 }) {
  const rust = fakeRust({ [A]: ["1", "2"], [B]: ["3"], [C]: ["4"], "C:\\": ["a", "b", "c"] });
  const save = vi.fn<(saved: Saved) => void>();
  const tabs = new Tabs(saved, (folder) => new Pane(rust.api, () => BY_NAME, folder), save);
  await tabs.wake();
  const names = () => tabs.view.tabs.map((tab) => tab.panes[tab.active]?.view.step.folder);
  const settled = () => new Promise((done) => setTimeout(done));
  return { ...rust, tabs, save, names, settled };
}

const entry = (path: string, is_folder: boolean): Entry => {
  const name = path.split("\\").at(-1) ?? "";
  const plain = { is_hidden: false, is_pending: false, marks: [], size: 0, modified: 0 };
  return { id: 1, path, name, is_folder, ...plain };
};

test("tabs come back as they were, and only the one on the screen is opened", async () => {
  const saved = { tabs: [one(A), { folders: [B, C], active: 1 }], tab: 1 };
  const { tabs, names, api, save } = await start(saved);
  expect([names(), tabs.view.at]).toEqual([[A, C], 1]);
  expect(shownIn(tabs.tab).map((pane) => pane.view.step.folder)).toEqual([B, C]);
  expect(api.openFolder.mock.calls.map(([folder]) => folder)).toEqual([B, C]);
  expect(save).not.toHaveBeenCalled();
});

test("a window without usable tabs still has one", async () => {
  for (const saved of [
    { tabs: [], tab: 0 },
    { tabs: [{ folders: [], active: 0 }], tab: 7 },
  ]) {
    const { tabs, names } = await start(saved);
    expect([names(), tabs.view.at]).toEqual([["C:\\"], 0]);
  }
  const { tabs, names } = await start({ tabs: [{ folders: [B], active: 1 }], tab: 9 });
  expect([names(), tabs.pane.view.step.folder]).toEqual([[B], B]);
});

test("everything that is different is saved, but never what somebody searched for", async () => {
  const { tabs, save, settled } = await start();
  const last = () => save.mock.lastCall?.[0];
  await tabs.pane.open(B);
  expect(last()).toEqual({ tabs: [one(B)], tab: 0 });
  tabs.split();
  tabs.switchPane();
  await tabs.pane.open(C);
  expect(last()).toEqual({ tabs: [{ folders: [B, C], active: 1 }], tab: 0 });
  await tabs.add(A);
  expect(last()).toEqual({ tabs: [{ folders: [B, C], active: 1 }, one(A)], tab: 1 });
  save.mockClear();
  await tabs.pane.type("secret");
  await settled();
  expect(save).not.toHaveBeenCalled();
  tabs.goTo(1);
  tabs.unsplit();
  expect(last()).toEqual({ tabs: [one(C), one(A)], tab: 0 });
});

test("a new tab comes after this one, and the next one takes the place of a closed one", async () => {
  const { tabs, names, open, settled } = await start({ tabs: [one(A), one(C)], tab: 0 });
  await tabs.add(B);
  expect([names(), tabs.view.at]).toEqual([[A, B, C], 1]);
  tabs.step(1);
  tabs.step(1);
  expect(tabs.view.at).toBe(0);
  tabs.step(-1);
  expect(tabs.view.at).toBe(2);
  tabs.step(-1);
  await settled();
  expect(open.size).toBe(3);

  tabs.close(tabs.tab.id);
  expect([names(), tabs.view.at]).toEqual([[A, C], 1]);
  tabs.close(tabs.tab.id);
  expect([names(), tabs.view.at]).toEqual([[A], 0]);
  await settled();
  expect(open.size).toBe(1); // the files of the others are gone from the memory
  // The window closes with the last one, and it is there the next time
  expect(tabs.close(tabs.tab.id)).toBe(false);
  expect(names()).toEqual([A]);
});

test("closing a tab beside this one stays here", async () => {
  const { tabs, names } = await start({ tabs: [one(A), one(B), one(C)], tab: 1 });
  const [first, , last] = tabs.view.tabs.map(({ id }) => id);
  tabs.close(first ?? 0);
  expect([names(), tabs.view.at]).toEqual([[B, C], 0]);
  tabs.close(last ?? 0);
  expect([names(), tabs.view.at]).toEqual([[B], 0]);
});

test("closed tabs come back in their place, with their history and the cursor", async () => {
  const { tabs, names, settled } = await start({ tabs: [one(B), one(A), one(C)], tab: 1 });
  await tabs.pane.folder.select(1);
  tabs.close(tabs.tab.id);
  await tabs.pane.open("C:\\");
  await tabs.pane.type("a");
  tabs.close(tabs.tab.id);
  expect(names()).toEqual([B]);
  tabs.reopen();
  await settled();
  expect([names(), tabs.pane.view.step.query]).toEqual([[B, "C:\\"], "a"]);
  expect(tabs.pane.list.current()?.path).toBe(A);
  await tabs.pane.back();
  await tabs.pane.back();
  expect(names()).toEqual([B, C]);
  tabs.reopen();
  await settled();
  expect([names(), tabs.view.at]).toEqual([[B, A, C], 1]);
  expect(tabs.pane.folder.current()?.name).toBe("2");
  tabs.reopen(); // there are no more
  expect(names()).toEqual([B, A, C]);
});

test("the second pane is a copy at first, and the same one when it comes back", async () => {
  const { tabs, settled } = await start();
  const left = tabs.pane;
  tabs.switchPane(); // there is only one
  expect(tabs.pane).toBe(left);
  tabs.split();
  await settled();
  expect(shownIn(tabs.tab).map((pane) => pane.folder.view.source.folder)).toEqual([A, A]);
  expect(tabs.pane).toBe(left);
  tabs.switchPane();
  const right = tabs.pane;
  await right.open(B);
  tabs.unsplit();
  expect(shownIn(tabs.tab)).toEqual([right]);
  tabs.split();
  expect(shownIn(tabs.tab)).toEqual([left, right]);
  expect(tabs.pane).toBe(right);
  tabs.activate(left);
  expect(tabs.pane).toBe(left);
});

test("only the active pane asks for the keys", async () => {
  const { tabs, settled } = await start({ tabs: [{ folders: [A, B], active: 0 }], tab: 0 });
  const wants = () => shownIn(tabs.tab).map((pane) => pane.takeKeys());
  expect(wants()).toEqual([false, false]); // the search field has them at first
  tabs.switchPane();
  expect(wants()).toEqual([false, true]);
  await tabs.add(C);
  expect(wants()).toEqual([false]); // and in a new tab too
  tabs.step(1);
  await settled();
  expect(wants()).toEqual([false, true]);
});

test("Enter, Ctrl+Enter and Shift+Enter open things in different places", async () => {
  const { tabs, names, api } = await start({ tabs: [one("C:\\")], tab: 0 });
  await tabs.open(entry(A, true), "here");
  expect(names()).toEqual([A]);
  await tabs.open(entry(B, true), "new_tab");
  expect([names(), tabs.view.at, tabs.pane.takeKeys()]).toEqual([[A, B], 1, true]);

  // The keys stay in this pane, so the next file can follow
  await tabs.open(entry(C, true), "other_pane");
  const [, other] = shownIn(tabs.tab);
  expect([names()[1], other?.view.step.folder]).toEqual([B, C]);
  expect([tabs.pane.takeKeys(), tabs.tab.active]).toEqual([true, 0]);
  await tabs.open(entry(`${A}\\2`, false), "other_pane");
  expect([other?.view.step.folder, other?.folder.current()?.name]).toEqual([A, "2"]);

  const file = entry(`${B}\\3`, false);
  await tabs.open(file, "here");
  await tabs.open(file, "new_tab"); // a file has no tab of its own
  expect(api.open).toHaveBeenCalledTimes(2);
  await tabs.pane.type("4");
  await tabs.open(entry(`${C}\\4`, false), "new_tab");
  expect([names()[1], tabs.pane.folder.current()?.name]).toEqual([C, "4"]);
  await tabs.pane.type("a");
  await tabs.open(entry(A, true), "its_folder");
  expect([names()[1], tabs.pane.folder.current()?.name]).toEqual(["C:\\", "a"]);
  expect(api.open).toHaveBeenCalledTimes(2);
});
