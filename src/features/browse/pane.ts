import type * as api from "../../lib/api";
import { isSame, nameOf, parentOf } from "../../lib/paths";
import type { Arrangement } from "../../lib/rust/Arrangement";
import type { Item } from "../../lib/rust/Item";
import type { NotOpened } from "../../lib/rust/NotOpened";
import type { Sorting } from "../../lib/rust/Sorting";
import { Store } from "../../lib/store";
import type { Text } from "../../locales/en";
import { BEST_FIRST, isSearch, List, type Source } from "./list";

/** One step of the history: a folder, or a search that was started in it. */
export type Step = Source & {
  /** How the results are sorted. For a folder that is in the settings. */
  sorting: Sorting;
  /** The file that the cursor was on, and how far the list was scrolled. */
  name: string | null;
  top: number | null;
};

/**
 * What went wrong. A function, so it follows the language. The first line is always there, and the
 * others come after a click.
 */
export type Notice = (text: Text) => string;

type PaneView = {
  step: Step;
  canGoBack: boolean;
  canGoForward: boolean;
  /** Somebody is typing an address. */
  isTyping: boolean;
  notice: Notice | null;
};

type Api = ConstructorParameters<typeof List>[0] & Pick<typeof api, "open" | "goTo">;

const START: Step = {
  folder: "",
  query: "",
  everywhere: true,
  sorting: BEST_FIRST,
  name: null,
  top: null,
};

/** Why a folder isn't on the screen. */
export function whyNot(text: Text, problem: NotOpened) {
  if (typeof problem === "object") return text.refusedFolder(problem.refused);
  return problem === "closed" ? text.closedFolder : text.goneFolder;
}

/** Where somebody is, where they have been, and what they look for. */
export class Pane extends Store<PaneView> {
  readonly folder: List;
  readonly results: List;
  readonly #api: Api;
  readonly #arrangement: (folder: string) => Arrangement;
  #steps: Step[];
  #at = 0;
  /** Done when there is an answer to everything that was typed. */
  #searched: Promise<void> = Promise.resolve();
  #wantsKeys = false;

  constructor(api: Api, arrangement: (folder: string) => Arrangement, folder: string) {
    const step = { ...START, folder };
    super({ step, canGoBack: false, canGoForward: false, isTyping: false, notice: null });
    this.folder = new List(api);
    this.results = new List(api);
    this.#api = api;
    this.#arrangement = arrangement;
    this.#steps = [step];
  }

  /** What is on the screen. Until the first results are there, that is still the folder. */
  get list() {
    return isSearch(this.view.step) && this.results.view.list ? this.results : this.folder;
  }

  /** Opens what belongs here, for a pane that comes on the screen. */
  wake = () => this.#arrive(false);

  /** Lets go of the files. The pane still knows where it is, so it can come back. */
  close = () => {
    this.#leave();
    this.folder.close();
    this.results.close();
  };

  tell = (notice: Notice | null) => this.show({ notice });

  typeAddress = (isTyping: boolean) => this.show({ isTyping });

  /** The keys go to the list, after something that leaves them without a place. */
  giveKeys = () => {
    this.#wantsKeys = true;
    this.show({});
  };

  /** True only once, for whoever can give the keys to the list. */
  takeKeys = () => {
    const wants = this.#wantsKeys;
    this.#wantsKeys = false;
    return wants;
  };

  /** Goes to a folder, with the cursor on `name` when there is one. */
  open = async (folder: string, name: string | null = null) => {
    this.tell(null);
    const { step } = this.view;
    const isOpen = !step.query && isSame(folder, step.folder) && !this.folder.view.problem;
    if (!isOpen || name) {
      this.#leave();
      this.#push({ ...START, folder, name, everywhere: step.everywhere });
      await this.#arrive(name !== null);
    }
    this.giveKeys();
  };

  /** Opens a folder here, and a file with its own program. */
  openItem = async ({ path, name, is_folder }: Pick<Item, "path" | "name" | "is_folder">) => {
    if (is_folder) return this.open(path);
    try {
      // For a shortcut to a folder, that folder comes back
      const behind = await this.#api.open(path);
      if (behind) await this.open(behind);
    } catch (reason) {
      this.notOpened(name, reason as NotOpened);
    }
  };

  notOpened = (name: string, why: NotOpened) =>
    this.tell((text) => {
      if (why === "gone") return text.gone(name);
      if (why === "too_long") return text.tooLong(name);
      return text.refused(name, typeof why === "object" ? why.refused : "");
    });

  /** Goes to the folder that this file or folder is in. */
  showInFolder = (path: string) => this.open(parentOf(path) ?? path, nameOf(path));

  /** Goes to an address that somebody has typed. */
  goTo = async (typed: string) => {
    this.typeAddress(false);
    try {
      const address = await this.#api.goTo(typed);
      if (address) await this.open(address.folder, address.name);
    } catch (reason) {
      const why = reason as NotOpened;
      this.tell((text) => (why === "gone" ? text.noAddress(typed) : whyNot(text, why)));
    }
    this.giveKeys();
  };

  up = async () => {
    const { step } = this.view;
    const parent = parentOf(step.folder);
    if (parent) await this.open(parent, nameOf(step.folder));
  };

  back = () => this.#go(-1);
  forward = () => this.#go(1);

  /** Called on every key press in the search field. */
  type = (query: string) => {
    this.tell(null);
    const { step } = this.view;
    const before = this.#steps[this.#at - 1];
    if (query.trim() === "") {
      const isBelow = before && !isSearch(before) && before.folder === step.folder;
      if (isSearch(step) && isBelow) {
        // Whoever clears the field is back in the folder, and can go forward to the results
        this.#at -= 1;
      } else {
        this.#change({ query, name: null, top: null });
      }
      return this.#arrive(false);
    }
    if (isSearch(step)) {
      // Enter opens the first one, so that must be the best match for what is typed now
      this.#change({ query, sorting: BEST_FIRST, name: null, top: null });
    } else {
      this.#leave();
      this.#push({ ...START, folder: step.folder, everywhere: step.everywhere, query });
      // Until there are new results, the folder is on the screen and not the older ones
      this.results.close();
    }
    return this.#search();
  };

  /** Searches everywhere, or only in this folder. */
  searchIn = (everywhere: boolean) => {
    if (everywhere === this.view.step.everywhere) return;
    this.#change({ everywhere, name: null, top: null });
    if (isSearch(this.view.step)) this.#search();
    else this.#tell();
  };

  /** Sorts the results. */
  sort = async (sorting: Sorting) => {
    this.#change({ sorting });
    this.#tell();
    this.giveKeys();
    await this.results.arrange(this.#arrangementOf(this.view.step));
  };

  /** Whoever types fast presses Enter before the rows are there, and must not get an older one. */
  chosen = async () => (await this.settled()).current();

  /** The list with the answer to everything that was typed so far. */
  settled = async () => {
    await this.#searched;
    return this.list;
  };

  #search() {
    this.#tell();
    const { step } = this.view;
    this.#searched = this.results.open(step, this.#arrangementOf(step));
    return this.#searched;
  }

  #arrangementOf(step: Step): Arrangement {
    if (!isSearch(step)) return this.#arrangement(step.folder);
    return { sorting: step.sorting, folders_first: false, hidden_files: true };
  }

  async #go(steps: number) {
    this.tell(null);
    if (this.#steps[this.#at + steps]) {
      this.#leave();
      this.#at += steps;
      await this.#arrive(false);
    }
    this.giveKeys();
  }

  /** Remembers what it looks like here, for whoever comes back. */
  #leave() {
    const { list } = this;
    if (!list.isAbout(this.view.step)) return;
    const path = list.current()?.path ?? null;
    const isName = path !== null && list === this.folder;
    this.#change({ name: isName ? nameOf(path) : path, top: list.top });
  }

  /** A list that is open already is only opened again when the cursor must go somewhere else. */
  async #arrive(isElsewhere: boolean) {
    this.#tell();
    const { step } = this.view;
    const list = isSearch(step) ? this.results : this.folder;
    if (!isElsewhere && list.isAbout(step)) return;
    if (list === this.results) list.close();
    await list.open(step, this.#arrangementOf(step), step.name, step.top);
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
