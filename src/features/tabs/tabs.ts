import type { Entry } from "../../lib/rust/Entry";
import type { Settings } from "../../lib/rust/Settings";
import { Store } from "../../lib/store";
import type { Pane } from "../browse/pane";

export type Tab = {
  /** Stays the same as long as the tab is open. */
  id: number;
  /** One or two. The second one stays when only one is on the screen, so it can come back. */
  panes: readonly Pane[];
  /** The pane that the keys go to. */
  active: number;
  isSplit: boolean;
};

type TabsView = { tabs: readonly Tab[]; at: number };
type Saved = Pick<Settings, "tabs" | "tab">;

/** Where a file or folder is opened. For a result it can also be shown in the folder it is in. */
export type Where = "here" | "new_tab" | "other_pane" | "its_folder";

const paneOf = ({ panes, active }: Tab) => panes[active] as Pane;

/** The panes of a tab that are on the screen, from left to right. */
export const shownIn = (tab: Tab) => (tab.isSplit ? tab.panes : [paneOf(tab)]);

/** The tabs of the window. There is always one, because the window closes with the last. */
export class Tabs extends Store<TabsView> {
  readonly #makePane: (folder: string) => Pane;
  readonly #save: (saved: Saved) => void;
  /** The ones that were closed since the window was opened, and where they were. */
  readonly #closed: { tab: Tab; place: number }[] = [];
  #last = 0;
  #saved: string;

  /** `saved` is how it was the last time. `save` is called when something is different by now. */
  constructor(saved: Saved, makePane: (folder: string) => Pane, save: (saved: Saved) => void) {
    super({ tabs: [], at: 0 });
    this.#makePane = makePane;
    this.#save = save;
    const usable = saved.tabs.filter(({ folders }) => folders.length > 0);
    const tabs = usable.map(({ folders, active }) => this.#newTab(folders.slice(0, 2), active));
    if (tabs.length === 0) tabs.push(this.#newTab(["C:\\"]));
    this.view = { tabs, at: Math.min(saved.tab, tabs.length - 1) };
    this.#saved = JSON.stringify(this.#toSave());
    this.subscribe(this.#keep);
  }

  /** The tab on the screen. */
  get tab() {
    return this.view.tabs[this.view.at] as Tab;
  }

  /** The pane that the keys go to. */
  get pane() {
    return paneOf(this.tab);
  }

  /** Opens what belongs on the screen. */
  wake = () => Promise.all(shownIn(this.tab).map((pane) => pane.wake()));

  async #wakeWithKeys() {
    await this.wake();
    this.pane.giveKeys();
  }

  /** Adds a tab after this one, and goes to it. */
  add = (folder: string) => {
    const { tabs, at } = this.view;
    this.show({ tabs: tabs.toSpliced(at + 1, 0, this.#newTab([folder])), at: at + 1 });
    return this.wake();
  };

  /** False for the last one. It stays, so it is there the next time the window opens. */
  close = (id: number) => {
    const { tabs, at } = this.view;
    const place = tabs.findIndex((tab) => tab.id === id);
    const tab = tabs[place];
    if (!tab || tabs.length === 1) return false;
    this.#closed.push({ tab, place });
    // The tab to the right takes its place
    const isLeft = place < at || at === tabs.length - 1;
    this.show({ tabs: tabs.toSpliced(place, 1), at: isLeft ? at - 1 : at });
    for (const pane of tab.panes) pane.close();
    this.#wakeWithKeys();
    return true;
  };

  /** Brings back the tab that was closed last. */
  reopen = () => {
    const last = this.#closed.pop();
    if (!last) return;
    const { tab, place } = last;
    const at = Math.min(place, this.view.tabs.length);
    this.show({ tabs: this.view.tabs.toSpliced(at, 0, tab), at });
    this.#wakeWithKeys();
  };

  goTo = (id: number) => {
    this.show({ at: this.view.tabs.findIndex((tab) => tab.id === id) });
    this.#wakeWithKeys();
  };

  /** Goes to the next tab, or with -1 to the one before. After the last one comes the first. */
  step = (steps: number) => {
    const { tabs, at } = this.view;
    this.show({ at: (at + steps + tabs.length) % tabs.length });
    this.#wakeWithKeys();
  };

  /** Two panes beside each other: the one from before, or the same folder a second time. */
  split = () => {
    const { panes, isSplit } = this.tab;
    if (isSplit) return;
    const { folder } = this.pane.view.step;
    this.#change({ panes: panes[1] ? panes : [...panes, this.#newPane(folder)], isSplit: true });
    this.#wakeWithKeys();
  };

  /** Only the active pane. */
  unsplit = () => {
    this.#change({ isSplit: false });
    this.pane.giveKeys();
  };

  switchPane = () => {
    const { active, isSplit } = this.tab;
    if (isSplit) this.#change({ active: 1 - active });
    this.pane.giveKeys();
  };

  /** Somebody has clicked in this pane. */
  activate = (pane: Pane) => {
    const active = this.tab.panes.indexOf(pane);
    if (active !== this.tab.active) this.#change({ active });
  };

  open = async (entry: Entry, where: Where) => {
    const { path, is_folder } = entry;
    const { pane } = this;
    pane.tell(null);
    if (where === "other_pane") {
      this.split();
      const other = this.tab.panes[1 - this.tab.active] as Pane;
      // The keys stay here, so the next file can follow
      await (is_folder ? other.open(path) : other.showInFolder(path));
      this.pane.giveKeys();
    } else if (where === "new_tab" && is_folder) {
      await this.add(path);
      this.pane.giveKeys();
    } else if (where === "here" || pane.list === pane.folder) {
      await pane.openItem(entry);
    } else {
      await pane.showInFolder(path);
    }
  };

  /**
   * Opens several at once: files with their own programs, and each folder in a new tab. As with one
   * file, Ctrl+Enter shows where a result is and doesn't open it, and that works for one at a time.
   */
  openAll = async (entries: Entry[], where: Where) => {
    const { pane } = this;
    const files = entries.filter((entry) => !entry.is_folder);
    const folders = entries.filter((entry) => entry.is_folder);
    const opensFiles = where === "here" || pane.list === pane.folder;
    pane.tell(opensFiles || folders.length > 0 ? null : (text) => text.oneAtATime);
    // Files first, because a new tab leaves this pane, and nobody would see what went wrong
    for (const file of opensFiles ? files : []) await pane.openItem(file);
    for (const { path } of folders) await this.add(path);
    this.pane.giveKeys();
  };

  #newTab(folders: string[], active = 0): Tab {
    this.#last += 1;
    const panes = folders.map((folder) => this.#newPane(folder));
    const isSplit = panes.length > 1;
    return { id: this.#last, panes, active: active < panes.length ? active : 0, isSplit };
  }

  #newPane(folder: string) {
    const pane = this.#makePane(folder);
    pane.subscribe(this.#keep);
    return pane;
  }

  #change(change: Partial<Tab>) {
    const { tabs, at } = this.view;
    this.show({ tabs: tabs.with(at, { ...this.tab, ...change }) });
  }

  /** A search comes back as its folder, so nobody can read in a file what was searched for. */
  #toSave(): Saved {
    const tabs = this.view.tabs.map((tab) => ({
      folders: shownIn(tab).map((pane) => pane.view.step.folder),
      active: tab.isSplit ? tab.active : 0,
    }));
    return { tabs, tab: this.view.at };
  }

  #keep = () => {
    const now = this.#toSave();
    const saved = JSON.stringify(now);
    if (saved === this.#saved) return;
    this.#saved = saved;
    this.#save(now);
  };
}
