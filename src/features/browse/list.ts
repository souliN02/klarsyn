import type * as api from "../../lib/api";
import { Pages } from "../../lib/pages";
import { isSame, nameOf, parentOf } from "../../lib/paths";
import type { Arrangement } from "../../lib/rust/Arrangement";
import type { Entry } from "../../lib/rust/Entry";
import type { Found } from "../../lib/rust/Found";
import type { NotOpened } from "../../lib/rust/NotOpened";
import type { Opened } from "../../lib/rust/Opened";
import type { Overview } from "../../lib/rust/Overview";
import type { Rows } from "../../lib/rust/Rows";
import type { Sorting } from "../../lib/rust/Sorting";
import { Store } from "../../lib/store";
import { rowAfter } from "./keys";
import { layout } from "./layout";
import {
  everything,
  isSelected,
  NOTHING,
  only,
  rowsOf,
  type Selection,
  sizeOf,
  toggle,
  without,
} from "./selection";

/** More rows than fit on a screen, for the first moment of a list. */
const SCREEN = 60;
/** Letters that follow each other within this time are the start of one name. */
const TYPING = 1000;
/** Whoever goes on typing doesn't need the rest of the results. */
const PAUSE = 250;
/** How long to wait before every look for a new file. Search results know it a moment later. */
const TRIES = [0, 100, 200, 400];
/** At most so many new files come with one action. */
const MOST_NEW = 1000;

export const BEST_FIRST: Sorting = { by: "best", descending: false };

type Api = Pick<
  typeof api,
  | "openFolder"
  | "openSearch"
  | "checkList"
  | "listRows"
  | "arrangeList"
  | "idsBetween"
  | "rowStartingWith"
  | "findRows"
  | "chosenRows"
  | "closeList"
>;

/** A folder or, when there is a query, what is found in it or everywhere. */
export type Source = { folder: string; query: string; everywhere: boolean };

/** A file whose name is being changed in its row. */
export type Naming = {
  id: number;
  path: string;
  typed: string;
  /** `saving` shows the new name already, and `refused` is the field again because that failed. */
  state: "typing" | "saving" | "refused";
};

export type ListView = {
  source: Source;
  sorting: Sorting;
  /** The number that Rust has for the list, or 0 when there is none. */
  list: number;
  rows: number;
  leftOut: number;
  isReading: boolean;
  /** What a search has found besides the rows. */
  found: Found | null;
  problem: NotOpened | null;
  /** The row that the keys go on from. */
  cursor: number;
  selection: Selection;
  naming: Naming | null;
  /** Where the list must scroll to. Always a new one, so the same place can be asked for twice. */
  scroll: { top: number };
  /** The row that was reached last, and must be on the screen. */
  reveal: { row: number };
};

/** What the cursor and the selection do when a row is clicked, or reached with the keys. */
export type How = "only" | "toggle" | "range" | "move";

export type Press = Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey" | "timeStamp">;

const EMPTY: ListView = {
  source: { folder: "", query: "", everywhere: true },
  sorting: BEST_FIRST,
  list: 0,
  rows: 0,
  leftOut: 0,
  isReading: false,
  found: null,
  problem: null,
  cursor: 0,
  selection: NOTHING,
  naming: null,
  scroll: { top: 0 },
  reveal: { row: 0 },
};

/** Goes on counting after the page was loaded again, because the service remembers the highest. */
let searches = Date.now();

export const isSearch = ({ query }: Source) => query.trim() !== "";

/** The files in a pane: their rows, what is selected, and what others change in them meanwhile. */
export class List extends Store<ListView> {
  /** How far the list is scrolled down. The list on the screen keeps this up to date. */
  top = 0;
  /** How many rows a page has. The list on the screen keeps this up to date too. */
  page = 10;
  /** When somebody has selected something last, as `performance.now()` says it. */
  chosenAt = 0;

  readonly #api: Api;
  readonly #pages: Pages<Entry>;
  #newest = 0;
  #sorting = BEST_FIRST;
  #onScreen: [first: number, last: number] = [0, 0];
  /** The file with the cursor, also when that row was scrolled past long ago. */
  #reached: Entry | undefined;
  /** Somebody went to a row. Until then the first result is selected, for whoever presses Enter. */
  #hasChosen = false;
  /** Done when the last click or key has selected what it leads to. */
  #selecting: Promise<void> = Promise.resolve();
  /** The other end of what a click with Shift selects. */
  #start: number | undefined;
  #letters = "";
  #typedAt = -TYPING;
  #openedAt = 0;
  /** Goes up with every list that is opened, so an older one that is slower is never shown. */
  #turn = 0;
  #last: Promise<unknown> = Promise.resolve();
  #checking: Promise<void> | null = null;

  constructor(api: Api) {
    super(EMPTY);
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

  /** This list is open already. */
  isAbout = ({ folder, query, everywhere }: Source) => {
    const { source, list, problem } = this.view;
    if (!list || problem || source.folder !== folder || source.query !== query) return false;
    return !isSearch(source) || source.everywhere === everywhere;
  };

  /**
   * Opens a folder or a search, with the cursor on `name`. For a result that is its whole path.
   * `top` is how far the list was scrolled the last time.
   */
  open = async (
    source: Source,
    arrangement: Arrangement,
    name: string | null = null,
    top: number | null = null,
  ) => {
    this.#turn += 1;
    const turn = this.#turn;
    const before = this.view.list;
    const { folder, query, everywhere } = source;
    const start = { ...EMPTY, source: { folder, query, everywhere } };
    try {
      const opened = await this.#ask(source, arrangement, name, turn);
      if (!opened) return;
      const { list, overview, rows } = opened;
      const place = opened.place ?? (overview.found && rows.length > 0 ? 0 : null);
      const lines = layout(overview.rows, overview.found);
      const scroll = { top: top ?? lines.topToShow(opened.place ?? 0) };
      const first = lines.rowAt(scroll.top);
      const load = (start: number, count: number) => this.#api.listRows(list, start, count);
      const isHere = rows.length >= Math.min(first + SCREEN, overview.rows);
      const pages = isHere
        ? new Map([[0, rows]])
        : await this.#pages.fetch(first, first + SCREEN, load);
      const [reached] = place === null ? [] : [rows[place] ?? (await load(place, 1))[0]];
      if (turn !== this.#turn) {
        this.#api.closeList(list);
        return;
      }
      this.#pages.replace(pages);
      this.#newest = overview.newest;
      this.#sorting = arrangement.sorting;
      this.#onScreen = [first, first + SCREEN];
      this.#openedAt = performance.now();
      this.top = scroll.top;
      this.#reached = reached;
      this.#start = reached?.id;
      this.#hasChosen = opened.place !== null;
      this.chosenAt = this.#hasChosen ? performance.now() : 0;
      const cursor = place ?? 0;
      const selection = reached ? only([reached.id]) : NOTHING;
      this.show({ ...start, ...this.#shape(overview), list, cursor, selection, scroll });
    } catch (problem) {
      if (turn !== this.#turn) return;
      this.#forget();
      this.show({ ...start, problem: problem as NotOpened });
    }
    if (before) this.#api.closeList(before);
  };

  async #ask(source: Source, arrangement: Arrangement, name: string | null, turn: number) {
    const { folder, query, everywhere } = source;
    if (!isSearch(source)) return this.#api.openFolder(folder, arrangement, name);
    const { sorting } = arrangement;
    let opened: Opened | null = null;
    // There is no answer after a newer search. When that was one in the other pane, ask again
    while (!opened && turn === this.#turn) {
      searches += 1;
      opened = await this.#api.openSearch(searches, query, folder, everywhere, sorting, name);
    }
    return opened;
  }

  close = () => {
    this.#turn += 1;
    if (this.view.list) this.#api.closeList(this.view.list);
    this.#forget();
    this.show(EMPTY);
  };

  #forget() {
    this.#pages.replace(new Map());
    this.#reached = undefined;
    this.top = 0;
  }

  #shape({ rows, left_out, is_reading, found }: Overview) {
    // With too many results only the best ones are here, and those are never sorted
    const sorting = found?.is_cut ? BEST_FIRST : this.#sorting;
    return { rows, leftOut: left_out, isReading: is_reading, found, sorting };
  }

  /** Asks if something is different by now, and gets the rest of the results. */
  check = () => {
    if (!this.view.list) return Promise.resolve();
    const check = (list: number, ids: number[]) => this.#api.checkList(list, ids);
    this.#checking ??= this.#change(check).finally(() => {
      this.#checking = null;
    });
    return this.#checking;
  };

  /** The same for whoever knows that something has changed. An earlier question is too old for that. */
  checkAgain = async () => {
    await this.#checking;
    await this.check();
  };

  /** The same for the list on the screen, but not in the way of somebody who is typing. */
  look = () => {
    const { found, isReading } = this.view;
    const isNew = performance.now() - this.#openedAt < PAUSE;
    return found && isReading && isNew ? Promise.resolve() : this.check();
  };

  /** Only the first results come at once. Some things can't be done before all of them are here. */
  #complete = async () => {
    const { list } = this.view;
    // The first check can still be one for an older list
    while (list === this.view.list && this.view.found && this.view.isReading) await this.check();
  };

  /** Sorts the list, and shows or hides the hidden files. */
  arrange = (arrangement: Arrangement) =>
    this.#change((list, ids) => {
      this.#sorting = arrangement.sorting;
      return this.#api.arrangeList(list, arrangement, ids);
    }, true);

  /**
   * Takes over a list that is different by now. Whoever looks at it must not lose their place, so
   * the first row on the screen stays where it is. After sorting, the cursor decides.
   */
  #change(
    ask: (list: number, ids: number[]) => Promise<Overview | null>,
    isSorted = false,
  ): Promise<void> {
    const change = async () => {
      const { list, cursor, rows, found } = this.view;
      const seen: { row: number; id: number }[] = [];
      for (let row = layout(rows, found).rowAt(this.top); row <= this.#onScreen[1]; row++) {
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
    const [before, after] = [seen[kept]?.row ?? 0, places[kept] ?? 0];
    const lines = layout(overview.rows, overview.found);
    // At the very top, somebody wants to see what is new there
    const isKept = this.top > 0 && kept >= 0;
    const moved = isKept ? after - before : 0;
    const shift = isKept
      ? lines.topOf(after) - layout(this.view.rows, this.view.found).topOf(before)
      : 0;
    // Whoever sorts without having chosen a file wants to see what comes first now
    const isAtTop = isSorted && !(this.#hasChosen && sizeOf(this.view.selection) > 0);
    const topNow = () => {
      if (isSorted) return isAtTop ? 0 : lines.topToShow(place);
      return Math.max(0, this.top + shift);
    };
    const first = lines.rowAt(topNow());
    const pages = await this.#pages.fetch(first, first + SCREEN);
    if (list !== this.view.list) return;

    this.#pages.replace(pages);
    this.#newest = overview.newest;
    const last = Math.max(0, overview.rows - 1);
    const scroll = isSorted || shift !== 0 ? { top: topNow() } : this.view.scroll;
    if (scroll !== this.view.scroll) this.top = scroll.top;
    // The keys can have moved the cursor while the rows were on their way
    const wanted = this.view.cursor === cursor ? place : this.view.cursor + moved;
    const { naming } = this.view;
    if (isAtTop) this.#reached = this.row(0);
    this.show({
      ...this.#shape(overview),
      problem: null,
      cursor: isAtTop ? 0 : Math.min(wanted, last),
      selection: without(this.view.selection, overview.gone),
      naming: naming && !overview.gone.includes(naming.id) ? naming : null,
      scroll,
    });
    const isNothing = sizeOf(this.view.selection) === 0;
    if (overview.found && !this.#hasChosen && (isAtTop || isNothing)) this.#selectFirst();
  }

  /** The best result has the cursor from the start. */
  #selectFirst() {
    const first = this.row(0);
    if (!first) return;
    this.#reached = first;
    this.#start = first.id;
    this.show({ cursor: 0, selection: only([first.id]) });
  }

  /** From now on the selection belongs to somebody, and nothing else may be selected by itself. */
  #choose() {
    this.#hasChosen = true;
    this.chosenAt = performance.now();
  }

  select = (row: number, how: How = "only") => {
    this.#selecting = this.#select(row, how);
    return this.#selecting;
  };

  async #select(row: number, how: How) {
    const { list, rows } = this.view;
    if (row < 0 || row >= rows) return;
    this.#choose();
    this.#reached = this.row(row);
    this.show({ cursor: row, reveal: { row } });
    if (!this.#reached || how === "range") await this.#complete();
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
  }

  selectAll = () => {
    this.#choose();
    const { list } = this.view;
    const select = async () => {
      await this.#complete();
      if (list !== this.view.list) return; // somebody has typed something else meanwhile
      this.show({ selection: everything(this.#newest, this.view.rows) });
    };
    this.#selecting = select();
    return this.#selecting;
  };

  selectNothing = () => {
    this.#choose();
    this.show({ selection: NOTHING });
  };

  /** A right-click on a row. The selection stays when this row is a part of it. */
  point = (row: number) => {
    const entry = this.row(row);
    if (!entry || !isSelected(this.view.selection, entry.id)) {
      this.select(row);
      return;
    }
    this.#choose();
    this.#reached = entry;
    this.show({ cursor: row });
  };

  /** Somebody is going to do something with what is selected now, so new files don't change that. */
  keepSelection = () => this.#choose();

  /**
   * The selected rows, for whatever is done with them, or nothing. Whoever presses Ctrl+A and
   * Delete fast means all of them. Afterwards no other result may be selected by itself, or the
   * same key again would mean a file that nobody has chosen.
   */
  chosen = async (): Promise<Rows | null> => {
    const { list } = this.view;
    await this.#selecting;
    // Whoever has typed something else meanwhile didn't mean any of the new results
    if (list !== this.view.list) return null;
    this.#hasChosen = true;
    const { selection } = this.view;
    return sizeOf(selection) > 0 ? rowsOf(list, selection) : null;
  };

  /**
   * Selects files that have just come, with the cursor on the first. Not when somebody has selected
   * something after `since`. Says whether they are selected.
   */
  selectNew = async (paths: string[], since: number) => {
    const { list, source } = this.view;
    const isHere = (path: string) =>
      isSearch(source) || isSame(parentOf(path) ?? "", source.folder);
    const wanted = paths.filter(isHere);
    if (wanted.length === 0) return false;
    for (const wait of TRIES) {
      if (wait > 0) {
        await new Promise((done) => setTimeout(done, wait));
        await this.check();
      }
      const found = await this.#find(list, wanted);
      const row = found[0]?.[1] ?? 0; // from top to bottom
      const entry =
        found.length > 0 && (this.row(row) ?? (await this.#api.listRows(list, row, 1))[0]);
      if (list !== this.view.list || this.chosenAt > since) return false;
      if (!entry) continue;
      this.#hasChosen = true;
      this.#reached = entry;
      this.#start = entry.id;
      this.show({ cursor: row, selection: only(found.map(([id]) => id)), reveal: { row } });
      return true;
    }
    return false;
  };

  async #find(list: number, paths: string[]) {
    const found = await this.#api.findRows(list, paths.map(nameOf));
    if (!isSearch(this.view.source) || found.length === 0) return found;
    // Results in other folders can have the same name
    const rows = { list, ids: found.map(([id]) => id), all: null };
    const entries = await this.#api.chosenRows(rows, MOST_NEW);
    const right = new Set(entries.filter(({ path }) => paths.includes(path)).map(({ id }) => id));
    return found.filter(([id]) => right.has(id));
  }

  /** The name of the file with the cursor becomes a field. */
  startNaming = () => {
    const entry = this.current();
    if (!entry || this.view.naming?.id === entry.id) return;
    const { id, path } = entry;
    // Windows shows another name for some of its folders, but this is the one that changes
    const naming: Naming = { id, path, typed: nameOf(path), state: "typing" };
    this.show({ naming, reveal: { row: this.view.cursor } });
  };

  changeNaming = (change: Partial<Naming>) => {
    const { naming } = this.view;
    if (naming) this.show({ naming: { ...naming, ...change } });
  };

  stopNaming = () => this.show({ naming: null });

  /** Does what a key means in a list, and says whether it means anything. */
  press = ({ key, ctrlKey, shiftKey, altKey, timeStamp }: Press) => {
    // Ctrl and Alt together is AltGr, which only types a character
    const isTyped = key.length === 1 && ctrlKey === altKey;
    if (altKey && !isTyped) return false;
    const { cursor, rows, selection } = this.view;
    // The first row has the cursor from the start, but nothing shows that yet
    const isNew = key === "ArrowDown" && cursor === 0 && sizeOf(selection) === 0;
    const row = isNew ? 0 : rowAfter(key, cursor, rows, this.page);
    if (row !== undefined) {
      this.select(row, shiftKey ? "range" : ctrlKey ? "move" : "only");
    } else if (key === " " && timeStamp - this.#typedAt > TYPING) {
      this.select(cursor, ctrlKey ? "toggle" : "only");
    } else if (isTyped) {
      this.#selecting = this.#type(key, timeStamp);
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
    const letters = isOne ? letter : this.#letters;
    const start = isOne && sizeOf(selection) > 0 ? cursor + 1 : cursor;
    await this.#complete();
    const row = await this.#api.rowStartingWith(list, letters, start);
    if (row !== null && list === this.view.list) await this.select(row);
  }
}
