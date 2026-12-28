import type * as api from "../../lib/api";
import type { Found } from "../../lib/rust/Found";
import type { Item } from "../../lib/rust/Item";
import type { Problem } from "../../lib/rust/Problem";
import type { Status } from "../../lib/rust/Status";

/** How many rows come with one question. */
export const PAGE = 200;
/** Whoever drags the scroll bar through a million rows shouldn't fill the memory with them. */
const MOST_PAGES = 30;

type List = {
  /** The number of the search that found this. */
  id: number;
  query: string;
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
export class Search {
  view: View = { list: null, status: null, problem: null };

  readonly #api: Api;
  readonly #listeners = new Set<() => void>();
  readonly #pages = new Map<number, (Item | null)[]>();
  #typed = "";
  /** Goes on counting after the page was loaded again, because the service remembers the highest. */
  #newest = Date.now();
  #searching = false;
  #loading = false;
  #wanted: [first: number, last: number] = [0, 0];

  constructor(api: Api) {
    this.#api = api;
  }

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  /** Searches for this. Called on every key press, so an answer can come too late to be used. */
  type = async (typed: string) => {
    this.#typed = typed;
    this.#newest += 1;
    const id = this.#newest;
    this.#searching = true;
    const found = await this.#ask(this.#api.search(id, typed));
    if (id !== this.#newest) return;
    this.#searching = false;
    if (found === undefined) {
      // Rows of another search would look like the answer to this one
      this.#show({ list: null });
    } else if (found) {
      this.#pages.clear();
      this.#show({ list: typed.trim() ? { id, query: typed, found } : null });
    }
  };

  /**
   * Asks how the service is doing. A list that isn't complete is made again, and so is an empty one,
   * or it would go on saying that there is no such file after somebody has made it.
   */
  check = async () => {
    const status = await this.#ask(this.#api.status());
    if (!status) return;
    this.#show({ status });
    if (this.#typed.trim() === "" || this.#searching) return;
    const found = this.view.list?.found;
    if (found?.state !== "up_to_date" || found.total === 0) await this.type(this.#typed);
  };

  /** `undefined` while the row is still on its way, and `null` when that file is gone. */
  row(row: number): Item | null | undefined {
    const found = this.view.list?.found;
    if (!found) return undefined;
    const last = row - (found.total - found.last.length);
    if (last >= 0) return found.last[last];
    if (row < found.added + PAGE) return found.rows[row];
    const place = row - found.added;
    return this.#pages.get(Math.floor(place / PAGE))?.[place % PAGE];
  }

  /** Gets the rows between these two, if they aren't there yet. */
  need = async (first: number, last: number) => {
    this.#wanted = [first, last];
    // One question at a time, so nobody waits for rows that were scrolled past long ago
    if (this.#loading) return;
    this.#loading = true;
    for (let page = this.#missing(); page !== undefined; page = this.#missing()) {
      if (!(await this.#load(page))) break;
    }
    this.#loading = false;
  };

  #missing() {
    const added = this.view.list?.found.added ?? 0;
    const [first, last] = this.#wanted;
    const lastPage = Math.floor((last - added) / PAGE);
    for (let page = Math.max(1, Math.floor((first - added) / PAGE)); page <= lastPage; page++) {
      if (!this.#pages.has(page)) return page;
    }
    return undefined;
  }

  async #load(page: number) {
    const list = this.view.list;
    if (!list) return false;
    const rows = await this.#ask(this.#api.rows(list.id, list.query, page * PAGE, PAGE));
    if (this.view.list?.id !== list.id) return true; // somebody typed something else
    if (rows) {
      this.#pages.set(page, rows);
      const [oldest] = this.#pages.keys();
      if (this.#pages.size > MOST_PAGES && oldest !== undefined) this.#pages.delete(oldest);
      this.#show({});
      return true;
    }
    // The service was started again, or has read a drive again
    if (rows === null) this.type(this.#typed);
    return false;
  }

  /** `undefined` when there was a problem. The view says which one until an answer comes. */
  async #ask<T>(answer: Promise<T>): Promise<T | undefined> {
    try {
      const value = await answer;
      if (this.view.problem) this.#show({ problem: null });
      return value;
    } catch (problem) {
      this.#show({ problem: problem as Problem, status: null });
      return undefined;
    }
  }

  #show(change: Partial<View>) {
    this.view = { ...this.view, ...change };
    for (const listener of this.#listeners) listener();
  }
}
