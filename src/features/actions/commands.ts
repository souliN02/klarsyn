import type * as api from "../../lib/api";
import { nameOf } from "../../lib/paths";
import type { Items } from "../../lib/rust/Items";
import type { NotOpened } from "../../lib/rust/NotOpened";
import type { Text } from "../../locales/en";
import { isSearch } from "../browse/list";
import type { Pane } from "../browse/pane";
import { isSelected, sizeOf } from "../browse/selection";
import type { Tabs, Where } from "../tabs/tabs";
import type { Actions } from "./actions";

/** Somebody who opens more than this at once has pressed the wrong key. */
export const MOST_TO_OPEN = 15;

/** What can be done with the selected files, or with the folder they are in. */
export type Command =
  | "open"
  | "open_with"
  | "open_in_tab"
  | "open_beside"
  | "show_in_folder"
  | "cut"
  | "copy"
  | "copy_path"
  | "paste"
  | "copy_across"
  | "move_across"
  | "rename"
  | "recycle"
  | "delete"
  | "undo"
  | "new_folder"
  | "new_file"
  | "terminal"
  | "code"
  | "properties";

type Api = Pick<
  typeof api,
  | "canPaste"
  | "chosenRows"
  | "copyPaths"
  | "openCode"
  | "openTerminal"
  | "openWith"
  | "putOnClipboard"
  | "showProperties"
>;

type Tools = {
  api: Api;
  tabs: Tabs;
  actions: Actions;
  /** New files get a name in this language. */
  text: Text;
  open: Tabs["open"];
};

/** The same for the keys, the menu and the buttons. All of them mean the active pane. */
export function commands({
  api,
  tabs,
  actions,
  text,
  open,
}: Tools): Record<Command, () => Promise<void>> {
  /** The folder in this pane. Results aren't in one, and then it says so. */
  const folderOf = (pane: Pane) => {
    const { step } = pane.view;
    if (!isSearch(step)) return step.folder;
    pane.tell((text) => text.noFolder);
    return null;
  };

  const withChosen = (act: (items: Items, pane: Pane) => unknown) => async () => {
    const { pane } = tabs;
    const rows = await (await pane.settled()).chosen();
    if (rows) await act({ rows }, pane);
  };

  const withFolder = (act: (folder: string, pane: Pane) => unknown) => async () => {
    const { pane } = tabs;
    const folder = folderOf(pane);
    if (folder !== null) await act(folder, pane);
  };

  /** For what can only be done with a single file. `none` is for when nothing is selected. */
  const withOne =
    (act: (path: string, pane: Pane) => unknown, none?: () => Promise<void>) => async () => {
      const { pane } = tabs;
      const list = await pane.settled();
      const rows = await list.chosen();
      if (!rows) return none?.();
      const { selection } = list.view;
      const entry = list.current();
      if (sizeOf(selection) > 1) pane.tell((text) => text.oneAtATime);
      else if (entry && isSelected(selection, entry.id)) await act(entry.path, pane);
    };

  const openChosen = (where: Where) => async () => {
    const { pane } = tabs;
    const entry = await pane.chosen();
    const count = sizeOf(pane.list.view.selection);
    if (count < 2 || where === "other_pane" || where === "its_folder") {
      if (entry) await open(entry, where);
    } else if (count > MOST_TO_OPEN) {
      pane.tell((text) => text.tooManyToOpen(MOST_TO_OPEN));
    } else {
      const rows = await pane.list.chosen();
      if (rows) await tabs.openAll(await api.chosenRows(rows, MOST_TO_OPEN), where);
    }
  };

  const toClipboard = (put: (items: Items) => Promise<void>) =>
    withChosen(async (items, pane) => {
      await put(items).catch(() => pane.tell((text) => text.clipboardBusy));
      // Files that were cut are dimmed, and the ones from before aren't any more
      await actions.look();
    });

  const across = (what: "copy" | "move") => async () => {
    const { pane, tab } = tabs;
    const other = tab.isSplit && tab.panes.find((one) => one !== pane);
    if (!other) {
      pane.tell((text) => text.needsTwoPanes);
    } else if (isSearch(other.view.step)) {
      pane.tell((text) => text.otherHasNoFolder);
    } else {
      const into = other.view.step.folder;
      await withChosen((items) => actions.start({ do: what, items, into }))();
    }
  };

  /** Starts a program of Windows, or says why it doesn't. */
  const startWith = (start: (path: string) => Promise<void>) => (path: string, pane: Pane) =>
    start(path).catch((why: NotOpened) => pane.notOpened(nameOf(path), why));
  const properties = startWith(api.showProperties);

  return {
    open: openChosen("here"),
    open_in_tab: openChosen("new_tab"),
    open_beside: openChosen("other_pane"),
    show_in_folder: openChosen("its_folder"),
    open_with: withOne(startWith(api.openWith)),
    cut: toClipboard((items) => api.putOnClipboard(items, true)),
    copy: toClipboard((items) => api.putOnClipboard(items, false)),
    copy_path: toClipboard(api.copyPaths),
    paste: withFolder(async (into, pane) => {
      if (await api.canPaste()) await actions.start({ do: "paste", into });
      else pane.tell((text) => text.nothingToPaste);
    }),
    copy_across: across("copy"),
    move_across: across("move"),
    rename: withOne((_, pane) => pane.list.startNaming()),
    recycle: withChosen((items) => actions.start({ do: "recycle", items })),
    delete: withChosen((items) => actions.start({ do: "delete", items })),
    undo: () => actions.start({ do: "undo" }),
    new_folder: withFolder((folder) =>
      actions.start({ do: "new_folder", folder, name: text.nameOfFolder }),
    ),
    new_file: withFolder((folder) =>
      actions.start({ do: "new_file", folder, name: text.nameOfFile }),
    ),
    terminal: withFolder(startWith(api.openTerminal)),
    code: withFolder(startWith(api.openCode)),
    properties: withOne(properties, withFolder(properties)),
  };
}
