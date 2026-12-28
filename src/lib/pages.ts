/** How many rows come with one question. */
export const PAGE = 200;
/** Whoever drags the scroll bar through a million rows shouldn't fill the memory with them. */
const MOST_PAGES = 30;

/** Nothing comes back when the list is gone. */
type Load<Row> = (start: number, count: number) => Promise<Row[] | null>;

/** The part of a list that the window has. The whole list stays in Rust. */
export class Pages<Row> {
  readonly #load: Load<Row>;
  readonly #arrived: () => void;
  #pages = new Map<number, Row[]>();
  #loading = false;
  #wanted: [first: number, last: number] = [0, 0];

  constructor(load: Load<Row>, arrived: () => void) {
    this.#load = load;
    this.#arrived = arrived;
  }

  /** `undefined` while the row is still on its way. */
  row(row: number): Row | undefined {
    return this.#pages.get(Math.floor(row / PAGE))?.[row % PAGE];
  }

  /** These are the rows of another list, or of the same one in another order. */
  replace(pages: Map<number, Row[]>) {
    this.#pages = pages;
  }

  /** Gets the pages with these rows, without showing them yet. */
  async fetch(first: number, last: number, load = this.#load) {
    const pages = new Map<number, Row[]>();
    for (let page = Math.floor(first / PAGE); page <= Math.floor(last / PAGE); page++) {
      pages.set(page, (await load(page * PAGE, PAGE)) ?? []);
    }
    return pages;
  }

  /** Gets the rows between these two, if they aren't there yet. */
  need = async (first: number, last: number) => {
    this.#wanted = [first, last];
    // One question at a time, so nobody waits for rows that were scrolled past long ago
    if (this.#loading) return;
    this.#loading = true;
    for (let page = this.#missing(); page !== undefined; page = this.#missing()) {
      const pages = this.#pages;
      const rows = await this.#load(page * PAGE, PAGE);
      if (!rows) break; // the window asks again when there is a new list
      if (pages !== this.#pages) continue; // it is another list by now
      pages.set(page, rows);
      const [oldest] = pages.keys();
      if (pages.size > MOST_PAGES && oldest !== undefined) pages.delete(oldest);
      this.#arrived();
    }
    this.#loading = false;
  };

  #missing() {
    const [first, last] = this.#wanted;
    const lastPage = Math.floor(last / PAGE);
    for (let page = Math.max(0, Math.floor(first / PAGE)); page <= lastPage; page++) {
      if (!this.#pages.has(page)) return page;
    }
    return undefined;
  }
}
