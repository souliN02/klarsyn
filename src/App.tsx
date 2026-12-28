import { WarningCircleIcon, XIcon } from "@phosphor-icons/react";
import { type KeyboardEvent, useCallback, useEffect, useRef, useState } from "react";
import { SettingsMenu } from "./components/SettingsMenu";
import { TitleBar } from "./components/TitleBar";
import { FolderList } from "./features/browse/FolderList";
import type { FolderView } from "./features/browse/folder";
import { type Shortcut, shortcut } from "./features/browse/keys";
import { PaneHeader } from "./features/browse/PaneHeader";
import type { Pane } from "./features/browse/pane";
import { Sidebar } from "./features/browse/Sidebar";
import { sizeOf } from "./features/browse/selection";
import { afterPaint, Meter } from "./features/search/meter";
import { ResultList, rowId } from "./features/search/ResultList";
import { SearchField } from "./features/search/SearchField";
import { describe, StatusLine, Trouble, WalkLine } from "./features/search/StatusLine";
import * as api from "./lib/api";
import { LanguageProvider, type Speech, useLanguage } from "./lib/language";
import { useNames } from "./lib/names";
import type { Item } from "./lib/rust/Item";
import type { NotOpened } from "./lib/rust/NotOpened";
import type { Settings } from "./lib/rust/Settings";
import type { Sorting } from "./lib/rust/Sorting";
import type { Choices } from "./lib/settings";
import { useView } from "./lib/store";

/** How often the window asks how complete the index is. */
const CHECK = 1000;
/** How often it looks for changes in the folder. A new file must be there within half a second. */
const LOOK = 250;
/** While a big folder is being read, the rest should be there as soon as it can be. */
const LOOK_FOR_MORE = 50;
const PAGE_OF_ROWS = 10;

// Section 14 wants the time from a key press to the rows on the screen
const meter = import.meta.env.DEV ? new Meter() : null;

/** What went wrong. A function, so it follows the language. */
type Notice = (text: Speech["text"]) => string;

type AppProps = { pane: Pane; choices: Choices };

export function App({ pane, choices }: AppProps) {
  const { settings } = useView(choices);
  const [notice, setNotice] = useState<Notice | null>(null);
  const tell = useCallback((notice: Notice | null) => setNotice(() => notice), []);

  useEffect(() => {
    // The window starts hidden, so nobody sees it before React has drawn it in the right language
    const start = async () => {
      const { settings, was_broken } = await choices.load();
      if (was_broken) tell((text) => text.settingsBroken);
      // The last folder can be gone by now
      for (const folder of [settings.folder, ...settings.pinned, "C:\\"]) {
        await pane.start(folder);
        if (!pane.folder.view.problem) break;
      }
    };
    start().finally(api.showWindow);
  }, [pane, choices, tell]);

  return (
    <LanguageProvider language={settings.language}>
      <Finder pane={pane} choices={choices} settings={settings} notice={notice} tell={tell} />
    </LanguageProvider>
  );
}

type FinderProps = AppProps & {
  settings: Settings;
  notice: Notice | null;
  tell: (notice: Notice | null) => void;
};

function Finder({ pane, choices, settings, notice, tell }: FinderProps) {
  const speech = useLanguage();
  const { text, number } = speech;
  const { step, canGoBack, canGoForward } = useView(pane);
  const { search, folder } = pane;
  const { list: results, status, problem } = useView(search);
  const view = useView(folder);
  const [isTyping, setIsTyping] = useState(false);
  const focusField = useRef<() => void>(null);
  const focusList = useRef<() => void>(null);
  /** Done when there is an answer to everything that was typed. */
  const answered = useRef<Promise<void>>(null);

  // Until the first results are there, the folder stays on the screen
  const list = step.query.trim() ? results : null;
  const selected = step.row;
  const [searched] = useNames([list?.folder ?? step.folder]);

  const save = useCallback(
    (saved: Promise<void>) =>
      saved.catch((reason) => tell((text) => text.settingsNotSaved(String(reason)))),
    [tell],
  );

  useEffect(() => {
    const check = () => {
      if (document.visibilityState === "visible") search.check();
    };
    check();
    const timer = setInterval(check, CHECK);
    document.addEventListener("visibilitychange", check);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", check);
    };
  }, [search]);

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    let isOver = false;
    const look = async () => {
      if (document.visibilityState === "visible") await folder.check();
      if (!isOver) timer = setTimeout(look, folder.view.isReading ? LOOK_FOR_MORE : LOOK);
    };
    look();
    return () => {
      isOver = true;
      clearTimeout(timer);
    };
  }, [folder]);

  // The window opens with this folder the next time
  useEffect(() => {
    const isNew = view.folder !== choices.view.settings.folder;
    if (view.list && isNew) save(choices.change({ folder: view.folder }));
  }, [view.list, view.folder, choices, save]);

  /** The keys go to whatever is on the screen by now. */
  const settle = useCallback(() => {
    requestAnimationFrame(() => {
      if (pane.view.step.query) focusField.current?.();
      else focusList.current?.();
    });
  }, [pane]);

  const openFolder = useCallback(
    async (path: string, name: string | null = null) => {
      tell(null);
      await pane.open(path, name);
      settle();
    },
    [pane, settle, tell],
  );

  const openItem = useCallback(
    async ({ path, name, is_folder }: Pick<Item, "path" | "name" | "is_folder">) => {
      if (is_folder) return openFolder(path);
      tell(null);
      try {
        const behind = await api.open(path);
        if (behind) await openFolder(behind);
      } catch (reason) {
        tell((text) => {
          const why = reason as NotOpened;
          if (why === "gone") return text.gone(name);
          if (why === "too_long") return text.tooLong(name);
          return text.refused(name, typeof why === "object" ? why.refused : "");
        });
      }
    },
    [openFolder, tell],
  );

  const showInFolder = useCallback(
    async ({ path }: Item) => {
      tell(null);
      await pane.showInFolder(path);
      settle();
    },
    [pane, settle, tell],
  );

  const goTo = async (typed: string) => {
    setIsTyping(false);
    try {
      const address = await api.goTo(typed);
      if (address) await openFolder(address.folder, address.name);
    } catch (reason) {
      tell((text) =>
        reason === "gone" ? text.noAddress(typed) : whyNot(text, reason as NotOpened),
      );
    }
  };

  const goBack = useCallback(async () => {
    tell(null);
    await pane.back();
    settle();
  }, [pane, settle, tell]);
  const goForward = useCallback(async () => {
    tell(null);
    await pane.forward();
    settle();
  }, [pane, settle, tell]);

  useEffect(() => {
    const does: Record<Shortcut, () => void> = {
      back: goBack,
      forward: goForward,
      up: () => pane.up().then(settle),
      search: () => {
        pane.searchIn(true);
        focusField.current?.();
      },
      search_here: () => {
        pane.searchIn(false);
        focusField.current?.();
      },
      address: () => setIsTyping(true),
    };
    const onKey = (event: globalThis.KeyboardEvent) => {
      const wanted = shortcut(event, event.target instanceof HTMLInputElement);
      if (!wanted) return;
      event.preventDefault();
      does[wanted]();
    };
    // Many mice have two buttons on the side for this
    const onMouse = (event: MouseEvent) => {
      if (event.button === 3) goBack();
      else if (event.button === 4) goForward();
    };
    // The browser's own menu has nothing for a file explorer. In the field it can copy and paste
    const onMenu = (event: MouseEvent) => {
      if (!(event.target instanceof HTMLInputElement)) event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mouseup", onMouse);
    window.addEventListener("contextmenu", onMenu);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mouseup", onMouse);
      window.removeEventListener("contextmenu", onMenu);
    };
  }, [pane, goBack, goForward, settle]);

  const [, setMeasured] = useState(0);
  // Every new list is painted once
  useEffect(() => {
    if (!meter) return;
    afterPaint(() => {
      meter.painted(performance.now());
      setMeasured(performance.now());
    });
  }, [list?.id]);

  const type = (typed: string, time: number) => {
    // The target is for two letters or more. One letter finds half of all files
    if (typed.trim().length > 1) meter?.pressed(time);
    tell(null);
    answered.current = pane.type(typed);
  };

  const start = async () => {
    tell(null);
    await api.startService().catch(() => tell((text) => text.notStarted));
    search.check();
  };

  /** Whoever types fast presses Enter before the rows are there, and must not get an older one. */
  const openSelected = async (open: (item: Item) => void) => {
    await answered.current;
    const item = search.row(pane.view.step.row);
    if (item) open(item);
  };

  const total = list?.found.total ?? 0;
  const onFieldKey = (event: KeyboardEvent) => {
    const steps: Record<string, number> = {
      ArrowDown: 1,
      ArrowUp: -1,
      PageDown: PAGE_OF_ROWS,
      PageUp: -PAGE_OF_ROWS,
    };
    const move = event.altKey ? undefined : steps[event.key];
    if (!step.query) {
      // With nothing to search for, these keys are meant for the folder
      if (!move && event.key !== "Escape") return;
      focusList.current?.();
    } else if (move) {
      pane.selectResult(Math.max(0, Math.min(total - 1, selected + move)));
    } else if (event.key === "Enter") {
      openSelected(event.ctrlKey ? showInFolder : openItem);
    } else if (event.key === "Escape") {
      type("", event.timeStamp);
    } else {
      return;
    }
    event.preventDefault();
  };

  const change = (change: Partial<Settings>) => {
    save(choices.change(change));
    if (!change.pinned) folder.arrange(choices.arrangement(step.folder));
  };
  const sort = (sorting: Sorting) => {
    save(choices.sort(step.folder, sorting));
    folder.arrange(choices.arrangement(step.folder));
    settle();
  };

  const query = list?.query.trim() ?? "";
  const isDone = list?.found.state === "up_to_date";
  const measured = meter?.result();
  return (
    <div className="flex h-full flex-col bg-body-tint">
      <TitleBar>
        <div data-tauri-drag-region className="h-full flex-1" />
        <SearchField
          focus={focusField}
          typed={step.query}
          selectedRow={total > 0 ? rowId(selected) : undefined}
          everywhere={step.everywhere}
          onEverywhere={problem ? undefined : pane.searchIn}
          onType={type}
          onKeyDown={onFieldKey}
        />
        <SettingsMenu onLanguage={(language) => save(choices.change({ language }))} />
      </TitleBar>
      <div className="flex min-h-0 flex-1 gap-3 px-3 pb-3">
        <Sidebar
          pinned={settings.pinned}
          current={list ? null : step.folder}
          onOpen={(path) => openFolder(path)}
        />
        <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden rounded-pane border border-accent bg-sheet">
          <PaneHeader
            folder={step.folder}
            title={
              list &&
              (list.folder === null
                ? text.resultsFor(query)
                : text.resultsIn(query, searched?.name ?? ""))
            }
            settings={settings}
            isTyping={isTyping}
            onTyping={(isTyping) => {
              setIsTyping(isTyping);
              if (!isTyping && document.activeElement?.closest("header")) settle();
            }}
            onBack={canGoBack ? goBack : undefined}
            onForward={canGoForward ? goForward : undefined}
            onOpen={openFolder}
            onGo={goTo}
            onChange={change}
          />
          {list && total > 0 && (
            <ResultList
              search={search}
              list={list}
              selected={selected}
              onSelect={pane.selectResult}
              onOpen={openItem}
              onShowInFolder={showInFolder}
            />
          )}
          {list && total === 0 && (
            <Message>
              {isDone
                ? list.folder === null
                  ? text.nothingFound(query)
                  : text.nothingFoundIn(query, searched?.name ?? "")
                : list.found.walked
                  ? text.walking(number(list.found.walked.names))
                  : describe(speech, 0, list.found.state)}
            </Message>
          )}
          {!list && view.rows > 0 && !view.problem && (
            <FolderList
              folder={folder}
              sorting={choices.arrangement(view.folder).sorting}
              focus={focusList}
              onOpen={openItem}
              onSort={sort}
            />
          )}
          {!list && (view.rows === 0 || view.problem) && <Message>{emptiness(text, view)}</Message>}
          <p role="status" className="sr-only">
            {list && text.files(total, number(total))}
          </p>
          {notice && (
            <div
              role="alert"
              className="flex shrink-0 items-start gap-2 border-edge border-t px-5 py-2 text-second"
            >
              <WarningCircleIcon size={16} weight="fill" className="mt-0.5 shrink-0 text-danger" />
              <span className="flex-1">{notice(text)}</span>
              <button
                type="button"
                aria-label={text.close}
                title={text.close}
                onClick={() => tell(null)}
                className="grid size-5 place-items-center rounded-row hover:bg-row-hover"
              >
                <XIcon size={14} />
              </button>
            </div>
          )}
          <footer className="flex min-h-9.5 shrink-0 flex-wrap items-center gap-x-6 gap-y-1 border-edge border-t px-5 py-1.5 text-ink-2 text-second">
            {!list && <FolderLine view={view} />}
            {list?.found.walked && <WalkLine walked={list.found.walked} isDone={isDone} />}
            <div className={`flex min-w-0 items-center gap-2 ${list ? "" : "ml-auto"}`}>
              {problem ? (
                <Trouble problem={problem} onStart={start} />
              ) : (
                <StatusLine status={status}>
                  {measured && (
                    <span className="ml-4 tabular-nums">
                      {`${measured.last} ms, 95% of ${measured.keys} keys within ${measured.most} ms`}
                    </span>
                  )}
                </StatusLine>
              )}
            </div>
          </footer>
        </main>
      </div>
    </div>
  );
}

function Message({ children }: { children: string }) {
  return <p className="m-auto max-w-120 p-6 text-center">{children}</p>;
}

/** Why a folder has no rows. A folder with only hidden files isn't empty. */
function emptiness(text: Speech["text"], { folder, isReading, leftOut, problem }: FolderView) {
  if (problem) return whyNot(text, problem);
  if (!folder || isReading) return "";
  return leftOut > 0 ? text.onlyHidden : text.emptyFolder;
}

function whyNot(text: Speech["text"], problem: NotOpened) {
  if (typeof problem === "object") return text.refusedFolder(problem.refused);
  return problem === "closed" ? text.closedFolder : text.goneFolder;
}

/** What there is in the folder, also what isn't shown. */
function FolderLine({ view }: { view: FolderView }) {
  const { text, number } = useLanguage();
  const { rows, leftOut, isReading, problem, selection } = view;
  if (problem) return null;
  if (isReading) return <span>{text.readingFolder}</span>;
  const selected = sizeOf(selection);
  const parts = [text.items(rows, number(rows))];
  if (leftOut > 0) parts.push(text.leftOut(leftOut, number(leftOut)));
  if (selected > 0) parts.push(text.selected(number(selected)));
  return <span className="tabular-nums">{parts.join(", ")}</span>;
}
