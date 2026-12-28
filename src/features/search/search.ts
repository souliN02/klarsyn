import type * as api from "../../lib/api";
import { Pages } from "../../lib/pages";
import type { Found } from "../../lib/rust/Found";
import type { Item } from "../../lib/rust/Item";
import type { Problem } from "../../lib/rust/Problem";
import type { Status } from "../../lib/rust/Status";
import { Store } from "../../lib/store";

/** Everywhere, or only in this folder. Without the service it is always the folder. */
export type Scope = { folder: string; everywhere: boolean };

type List = {
  /** The number of the search that found this. */
  id: number;
  query: string;
  /** The folder that was searched, or nothing when it was everywhere. */
  folder: string | null;
  found: Found;
};

export type View = {
  /** What was found, or nothing when the field is empty. It can be older than what is typed. */
  list: List | null;
  status: Status | null;
  problem: Problem | null;
};

type Api = Pick<typeof api, "search" | "rows" | "status">;

/** What is typed and what was found, and everything that can go wrong in between. */
export class Search extends Store<View> {
  readonly #api: Api;
  readonly #pages: Pages<Item | null>;
  #typed = "";
  #scope: Scope = { folder: "", everywhere: true };
  /** Goes on counting after the page was loaded again, because the service remembers the highest. */
  #newest = Date.now();
  #searching = false;

  constructor(api: Api) {
    super({ list: null, status: null, problem: null });
    this.#api = api;
    this.#pages = new Pages(
      (start, count) => this.#load(start, count),
      () => this.show({}),
    );
  }

  /** Searches for this. Called on every key press, so an answer can come too late to be used. */
  type = async (typed: string, scope = this.#scope) => {
    this.#typed = typed;
    this.#scope = scope;
    this.#newest += 1;
    const id = this.#newest;
    this.#searching = typed.trim() !== "";
    if (!this.#searching) {
      this.show({ list: null });
      return;
    }
    const { folder, everywhere } = scope;
    const found = await this.#api.search(id, typed, folder, everywhere);
    if (id !== this.#newest) return;
    this.#searching = false;
    if (!found) return;
    this.#pages.replace(new Map([[0, found.rows.slice(found.added)]]));
    const { problem } = found;
    const isInFolder = !everywhere || found.walked !== null;
    const list = { id, query: typed, folder: isInFolder ? folder : null, found };
    this.show(problem ? { list, problem, status: null } : { list });
  };

  /**
   * Asks how the service is doing. A list that isn't complete is made again, and so is an empty one,
   * or it would go on saying that there is no such file after somebody has made it.
   */
  check = async () => {
    const status = await this.#ask(this.#api.status());
    if (status) this.show({ status });
    if (this.#typed.trim() === "" || this.#searching) return;
    const found = this.view.list?.found;
    const isBack = status !== undefined && found?.problem;
    if (found?.state !== "up_to_date" || found.total === 0 || isBack) await this.type(this.#typed);
  };

  /** `undefined` while the row is still on its way, and `null` when that file is gone. */
  row(row: number): Item | null | undefined {
    const found = this.view.list?.found;
    if (!found) return undefined;
    const last = row - (found.total - found.last.length);
    if (last >= 0) return found.last[last];
    return row < found.added ? found.rows[row] : this.#pages.row(row - found.added);
  }

  /** Gets the rows between these two, if they aren't there yet. */
  need = (first: number, last: number) => {
    const added = this.view.list?.found.added ?? 0;
    return this.#pages.need(first - added, last - added);
  };

  async #load(start: number, count: number) {
    const list = this.view.list;
    if (!list) return null;
    const rows = await this.#ask(this.#api.rows(list.id, list.query, start, count));
    if (this.view.list?.id !== list.id) return []; // somebody typed something else
    // The service was started again or has stopped, or it has read a drive again
    if (!rows) this.type(this.#typed);
    return rows ?? null;
  }

  /** `undefined` when there was a problem. The view says which one until an answer comes. */
  async #ask<T>(answer: Promise<T>): Promise<T | undefined> {
    try {
      const value = await answer;
      if (this.view.problem) this.show({ problem: null });
      return value;
    } catch (problem) {
      this.show({ problem: problem as Problem, status: null });
      return undefined;
    }
  }
}
