import type { Rows } from "../../lib/rust/Rows";

/**
 * Which rows are selected: these ids and, after Ctrl+A, all that were there at that moment. Files
 * that come later have a higher id, so nobody deletes a file that was never on the screen.
 */
export type Selection = {
  ids: ReadonlySet<number>;
  all: { until: number; count: number; except: ReadonlySet<number> } | null;
};

export const NOTHING: Selection = { ids: new Set(), all: null };

export const only = (ids: Iterable<number>): Selection => ({ ids: new Set(ids), all: null });

/** `until` is the highest id in the list, and `count` how many rows it has. */
export const everything = (until: number, count: number): Selection => ({
  ids: new Set(),
  all: { until, count, except: new Set() },
});

const isInAll = ({ all }: Selection, id: number) => all !== null && id <= all.until;

export const isSelected = (selection: Selection, id: number) =>
  selection.ids.has(id) || (isInAll(selection, id) && !selection.all?.except.has(id));

export const sizeOf = ({ ids, all }: Selection) =>
  ids.size + (all ? all.count - all.except.size : 0);

/** The same for Rust, which finds the files behind the ids. */
export const rowsOf = (list: number, { ids, all }: Selection): Rows => ({
  list,
  ids: [...ids],
  all: all && { until: all.until, except: [...all.except] },
});

export function toggle(selection: Selection, id: number): Selection {
  const change = (ids: ReadonlySet<number>) =>
    new Set(ids.has(id) ? [...ids].filter((other) => other !== id) : [...ids, id]);
  const { ids, all } = selection;
  if (all && isInAll(selection, id)) return { ids, all: { ...all, except: change(all.except) } };
  return { ids: change(ids), all };
}

/** The same selection after these rows are gone. */
export function without(selection: Selection, gone: number[]): Selection {
  if (gone.length === 0) return selection;
  const ids = new Set(selection.ids);
  const except = new Set(selection.all?.except);
  for (const id of gone) {
    ids.delete(id);
    except.delete(id);
  }
  const count = (selection.all?.count ?? 0) - gone.filter((id) => isInAll(selection, id)).length;
  return { ids, all: selection.all && { ...selection.all, count, except } };
}
