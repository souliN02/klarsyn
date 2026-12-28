import { isSame, nameOf, parentOf } from "../../lib/paths";
import type { Arrangement } from "../../lib/rust/Arrangement";
import { Store } from "../../lib/store";
import { Search } from "../search/search";
import { Folder } from "./folder";

/** One step of the history: a folder, or a search that was started in it. */
export type Step = {
  folder: string;
  /** What is typed in the search field. Empty when the folder itself is shown. */
  query: string;
  everywhere: boolean;
  /** The selected row of the results. */
  row: number;
  /** The file that the cursor was on, and how far the list was scrolled. */
  name: string | null;
  top: number | null;
};

type PaneView = {
  step: Step;
  canGoBack: boolean;
  canGoForward: boolean;
};

const START: Step = { folder: "", query: "", everywhere: true, row: 0, name: null, top: null };

/** Where somebody is, where they have been, and what they look for. */
export class Pane extends Store<PaneView> {
  readonly folder: Folder;
  readonly search: Search;
  readonly #arrangement: (folder: string) => Arrangement;
  #steps = [START];
  #at = 0;

  constructor(
    rust: ConstructorParameters<typeof Folder>[0] & ConstructorParameters<typeof Search>[0],
    arrangement: (folder: string) => Arrangement,
  ) {
    super({ step: START, canGoBack: false, canGoForward: false });
    this.folder = new Folder(rust);
    this.search = new Search(rust);
    this.#arrangement = arrangement;
  }

  /** The first folder. There is no way back from it. */
  start = (folder: string) => {
    this.#steps = [{ ...START, folder }];
    this.#at = 0;
    return this.#arrive(true);
  };

  /** Goes to a folder, with the cursor on `name` when there is one. */
  open = async (folder: string, name: string | null = null) => {
    const { step } = this.view;
    if (!step.query && !name && isSame(folder, step.folder) && !this.folder.view.problem) return;
    this.#leave();
    this.#push({ ...START, folder, name, everywhere: step.everywhere });
    await this.#arrive(name !== null);
  };

  /** Goes to the folder that this file or folder is in. */
  showInFolder = (path: string) => this.open(parentOf(path) ?? path, nameOf(path));

  up = async () => {
    const { step } = this.view;
    const parent = parentOf(step.folder);
    if (parent) await this.open(parent, nameOf(step.folder));
  };

  back = () => this.#go(-1);
  forward = () => this.#go(1);

  /** Called on every key press in the search field. */
  type = (query: string) => {
    const { step } = this.view;
    const before = this.#steps[this.#at - 1];
    if (query.trim() && !step.query.trim()) {
      this.#leave();
      this.#push({ ...step, query, row: 0 });
    } else if (!query.trim() && before && !before.query && before.folder === step.folder) {
      // Whoever clears the field is back in the folder, and can go forward to the results
      this.#at -= 1;
    } else {
      this.#change({ query, row: 0 });
    }
    this.#tell();
    return this.#search();
  };

  /** Searches everywhere, or only in this folder. */
  searchIn = (everywhere: boolean) => {
    if (everywhere === this.view.step.everywhere) return;
    this.#change({ everywhere, row: 0 });
    this.#tell();
    this.#search();
  };

  selectResult = (row: number) => {
    this.#change({ row });
    this.#tell();
  };

  #search() {
    const { query, folder, everywhere } = this.view.step;
    return this.search.type(query, { folder, everywhere });
  }

  async #go(steps: number) {
    if (!this.#steps[this.#at + steps]) return;
    this.#leave();
    this.#at += steps;
    await this.#arrive(false);
  }

  /** Remembers what it looks like here, for whoever comes back. */
  #leave() {
    if (this.view.step.folder !== this.folder.view.folder) return;
    const path = this.folder.current()?.path;
    this.#change({ name: path === undefined ? null : nameOf(path), top: this.folder.top });
  }

  /** A folder that is open already is only opened again when the cursor must go somewhere else. */
  async #arrive(isElsewhere: boolean) {
    this.#tell();
    const { step } = this.view;
    const { folder, problem } = this.folder.view;
    const searched = this.#search();
    if (step.folder !== folder || problem || isElsewhere) {
      const arrangement = this.#arrangement(step.folder);
      await this.folder.open(step.folder, arrangement, step.name, step.top);
    }
    await searched;
  }

  #push(step: Step) {
    this.#at += 1;
    this.#steps = [...this.#steps.slice(0, this.#at), step];
  }

  #change(change: Partial<Step>) {
    this.#steps = this.#steps.map((step, at) => (at === this.#at ? { ...step, ...change } : step));
  }

  #tell() {
    const step = this.#steps[this.#at] ?? START;
    const canGoForward = this.#at < this.#steps.length - 1;
    this.show({ step, canGoBack: this.#at > 0, canGoForward });
  }
}
