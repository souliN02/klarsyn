import type * as api from "../../lib/api";
import { Pages } from "../../lib/pages";
import type { Arrangement } from "../../lib/rust/Arrangement";
import type { Entry } from "../../lib/rust/Entry";
import type { NotOpened } from "../../lib/rust/NotOpened";
import type { Overview } from "../../lib/rust/Overview";
import { Store } from "../../lib/store";
import { rowAfter } from "./keys";
import { everything, NOTHING, only, type Selection, sizeOf, toggle, without } from "./selection";

export const ROW = 34;
/** More rows than fit on a screen, for the first moment of a list. */
const SCREEN = 60;
/** How many rows there are above one that is brought into view. */
const ABOVE = 5;
/** Letters that follow each other within this time are the start of one name. */
const TYPING = 1000;

type Api = Pick<
  typeof api,
  | "openFolder"
  | "checkList"
  | "listRows"
  | "arrangeList"
  | "idsBetween"
  | "rowStartingWith"
  | "closeList"
>;

export type FolderView = {
  /** Empty before the first folder is open. */
  folder: string;
  /** The number that Rust has for the list, or 0 when the folder couldn't be opened. */
  list: number;
  rows: number;
  leftOut: number;
  isReading: boolean;
  problem: NotOpened | null;
  /** The row that the keys go on from. */
  cursor: number;
  selection: Selection;
  /** Where the list must scroll to. Always a new one, so the same place can be asked for twice. */
  scroll: { top: number };
  /** The row that was reached last, and must be on the screen. */
  reveal: { row: number };
};

/** What the cursor and the selection do when a row is clicked, or reached with the keys. */
export type How = "only" | "toggle" | "range" | "move";

export type Press = Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey" | "timeStamp">;

const shape = ({ rows, left_out, is_reading }: Overview) => ({
  rows,
  leftOut: left_out,
  isReading: is_reading,
});

const rowsAbove = (row: number) => Math.max(0, row - ABOVE) * ROW;

/** The folder in a pane: its rows, what is selected, and what others change in it meanwhile. */
export class Folder extends Store<FolderView> {
  /** How far the list is scrolled down. The list on the screen keeps this up to date. */
  top = 0;

  readonly #api: Api;
  readonly #pages: Pages<Entry>;
  #newest = 0;
  #onScreen: [first: number, last: number] = [0, 0];
  /** The file with the cursor, also when that row was scrolled past long ago. */
  #reached: Entry | undefined;
  /** The other end of what a click with Shift selects. */
  #start: number | undefined;
  #letters = "";
  #typedAt = -TYPING;
  /** Goes up with every folder that is opened, so an older one that is slower is never shown. */
  #turn = 0;
  #last: Promise<unknown> = Promise.resolve();
  #isChecking = false;

  constructor(api: Api) {
    super({
      folder: "",
      list: 0,
      rows: 0,
      leftOut: 0,
      isReading: false,
      problem: null,
      cursor: 0,
      selection: NOTHING,
      scroll: { top: 0 },
      reveal: { row: 0 },
    });
    this.#api = api;
    this.#pages = new Pages(
      (start, count) => api.listRows(this.view.list, start, count),
      () => this.show({}),
    );
  }

  row = (row: number) => this.#pages.row(row);

  /** The file that the cursor is on. */
  current = () => this.row(this.view.cursor) ?? this.#reached;

  need = (first: number, last: number) => {
    this.#onScreen = [first, last];
    return this.#pages.need(first, last);
  };

  /** Opens a folder, with the cursor on `name`. `top` is how far it was scrolled the last time. */
  open = async (
    folder: string,
    arrangement: Arrangement,
    name: string | null = null,
    top: number | null = null,
  ) => {
    this.#turn += 1;
    const turn = this.#turn;
    const before = this.view.list;
    const start = { folder, cursor: 0, selection: NOTHING, scroll: { top: 0 } };
    try {
      const { list, place, overview } = await this.#api.openFolder(folder, arrangement, name);
      const scroll = { top: top ?? rowsAbove(place ?? 0) };
      const first = Math.floor(scroll.top / ROW);
      const load = (start: number, count: number) => this.#api.listRows(list, start, count);
      const pages = await this.#pages.fetch(first, first + SCREEN, load);
      const [reached] = place === null ? [] : await load(place, 1);
      if (turn !== this.#turn) {
        this.#api.closeList(list);
        return;
      }
      this.#pages.replace(pages);
      this.#newest = overview.newest;
      this.#onScreen = [first, first + SCREEN];
      this.top = scroll.top;
      const cursor = place ?? 0;
      this.#reached = reached;
      this.#start = reached?.id;
      const selection = reached ? only([reached.id]) : NOTHING;
      this.show({ ...start, list, ...shape(overview), problem: null, cursor, selection, scroll });
    } catch (problem) {
      if (turn !== this.#turn) return;
      this.show({ ...start, list: 0, rows: 0, leftOut: 0, problem: problem as NotOpened });
    }
    if (before) this.#api.closeList(before);
  };

  /** Asks if something in the folder is different by now. */
  check = async () => {
    if (this.#isChecking || !this.view.list) return;
    this.#isChecking = true;
    await this.#change((list, ids) => this.#api.checkList(list, ids));
    this.#isChecking = false;
  };

  /** Sorts the list, and shows or hides the hidden files. */
  arrange = (arrangement: Arrangement) =>
    this.#change((list, ids) => this.#api.arrangeList(list, arrangement, ids), true);

  /**
   * Takes over a list that is different by now. Whoever looks at it must not lose their place, so
   * the first row on the screen stays where it is. After sorting, the cursor decides.
   */
  #change(
    ask: (list: number, ids: number[]) => Promise<Overview | null>,
    isSorted = false,
  ): Promise<void> {
    const change = async () => {
      const { list, cursor } = this.view;
      const seen: { row: number; id: number }[] = [];
      for (let row = Math.floor(this.top / ROW); row <= this.#onScreen[1]; row++) {
        const id = this.row(row)?.id;
        if (id !== undefined) seen.push({ row, id });
      }
      // No row has the number 0
      const ids = [this.current()?.id ?? 0, ...seen.map(({ id }) => id)];
      try {
        const overview = await ask(list, ids);
        if (overview && list === this.view.list) {
          await this.#take(list, overview, cursor, seen, isSorted);
        }
      } catch (problem) {
        if (list === this.view.list) this.show({ problem: problem as NotOpened });
      }
    };
    // One after the other, because each goes on from the rows that the last one has left
    const done = this.#last.then(change);
    this.#last = done;
    return done;
  }

  async #take(
    list: number,
    overview: Overview,
    cursor: number,
    seen: { row: number }[],
    isSorted: boolean,
  ) {
    const [ofCursor, ...places] = overview.places;
    const place = ofCursor ?? cursor;
    const kept = seen.findIndex((_, at) => places[at] != null);
    const [before, now] = [seen[kept]?.row ?? 0, places[kept] ?? 0];
    // At the very top, somebody wants to see what is new there
    const moved = this.top > 0 ? now - before : 0;
    const hasChosen = sizeOf(this.view.selection) > 0;
    const topNow = () => {
      if (isSorted) return hasChosen ? rowsAbove(place) : 0;
      return Math.max(0, this.top + moved * ROW);
    };
    const first = Math.floor(topNow() / ROW);
    const pages = await this.#pages.fetch(first, first + SCREEN);
    if (list !== this.view.list) return;

    this.#pages.replace(pages);
    this.#newest = overview.newest;
    const last = Math.max(0, overview.rows - 1);
    const scroll = isSorted || moved !== 0 ? { top: topNow() } : this.view.scroll;
    if (scroll !== this.view.scroll) this.top = scroll.top;
    // The keys can have moved the cursor while the rows were on their way
    const wanted = this.view.cursor === cursor ? place : this.view.cursor + moved;
    this.show({
      ...shape(overview),
      problem: null,
      cursor: Math.min(wanted, last),
      selection: without(this.view.selection, overview.gone),
      scroll,
    });
  }

  select = async (row: number, how: How = "only") => {
    const { list, rows } = this.view;
    if (row < 0 || row >= rows) return;
    this.show({ cursor: row, reveal: { row } });
    const entry = this.row(row) ?? (await this.#api.listRows(list, row, 1))[0];
    // The next key can be faster than the answer
    if (!entry || list !== this.view.list || row !== this.view.cursor) return;
    this.#reached = entry;
    if (how === "move") return;
    const { id } = entry;
    let selection = how === "toggle" ? toggle(this.view.selection, id) : only([id]);
    if (how === "range" && this.#start !== undefined) {
      selection = only(await this.#api.idsBetween(list, this.#start, id));
    } else {
      this.#start = id;
    }
    if (list === this.view.list && row === this.view.cursor) this.show({ selection });
  };

  selectAll = () => this.show({ selection: everything(this.#newest, this.view.rows) });

  selectNothing = () => this.show({ selection: NOTHING });

  /** Does what a key means in a list, and says whether it means anything. */
  press = ({ key, ctrlKey, shiftKey, altKey, timeStamp }: Press, page: number) => {
    // Ctrl and Alt together is AltGr, which only types a character
    const isTyped = key.length === 1 && ctrlKey === altKey;
    if (altKey && !isTyped) return false;
    const { cursor, rows, selection } = this.view;
    // The first row has the cursor from the start, but nothing shows that yet
    const isNew = key === "ArrowDown" && cursor === 0 && sizeOf(selection) === 0;
    const row = isNew ? 0 : rowAfter(key, cursor, rows, page);
    if (row !== undefined) {
      this.select(row, shiftKey ? "range" : ctrlKey ? "move" : "only");
    } else if (key === " " && timeStamp - this.#typedAt > TYPING) {
      this.select(cursor, ctrlKey ? "toggle" : "only");
    } else if (isTyped) {
      this.#type(key, timeStamp);
    } else if (ctrlKey && key.toLowerCase() === "a") {
      this.selectAll();
    } else if (key === "Escape") {
      this.selectNothing();
    } else {
      return false;
    }
    return true;
  };

  /** Goes to the next name that starts with what was typed. */
  async #type(letter: string, time: number) {
    this.#letters = time - this.#typedAt < TYPING ? this.#letters + letter : letter;
    this.#typedAt = time;
    const { list, cursor, selection } = this.view;
    // The same letter again leads to the next name with it
    const isOne = [...this.#letters].every((other) => other === letter);
    const start = isOne && sizeOf(selection) > 0 ? cursor + 1 : cursor;
    const row = await this.#api.rowStartingWith(list, isOne ? letter : this.#letters, start);
    if (row !== null && list === this.view.list) await this.select(row);
  }
}
