import { WarningCircleIcon, XIcon } from "@phosphor-icons/react";
import {
  type KeyboardEvent,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { SettingsMenu } from "./components/SettingsMenu";
import { TitleBar } from "./components/TitleBar";
import { afterPaint, Meter } from "./features/search/meter";
import { ResultList, rowId } from "./features/search/ResultList";
import { SearchField } from "./features/search/SearchField";
import { Start } from "./features/search/Start";
import { describe, StatusLine, Trouble } from "./features/search/StatusLine";
import type { Search } from "./features/search/search";
import * as api from "./lib/api";
import { LanguageProvider, type Speech, useLanguage } from "./lib/language";
import type { Item } from "./lib/rust/Item";
import type { Language } from "./lib/rust/Language";
import type { NotOpened } from "./lib/rust/NotOpened";

/** How often the window asks how complete the index is. */
const CHECK = 1000;
const PAGE_OF_ROWS = 10;

// Section 14 wants the time from a key press to the rows on the screen
const meter = import.meta.env.DEV ? new Meter() : null;

/** What went wrong. A function, so it follows the language. */
type Notice = (text: Speech["text"]) => string;

export function App({ search }: { search: Search }) {
  const [language, setLanguage] = useState<Language>("en");
  const [notice, setNotice] = useState<Notice | null>(null);
  const tell = useCallback((notice: Notice | null) => setNotice(() => notice), []);

  useEffect(() => {
    // The window starts hidden, so nobody sees it before React has drawn it in the right language
    const start = async () => {
      const { settings, was_broken } = await api.loadSettings();
      setLanguage(settings.language);
      if (was_broken) tell((text) => text.settingsBroken);
    };
    start().finally(api.showWindow);
  }, [tell]);

  const choose = (language: Language) => {
    setLanguage(language);
    api
      .saveSettings({ version: 1, language })
      .catch((reason) => tell((text) => text.settingsNotSaved(String(reason))));
  };

  return (
    <LanguageProvider language={language}>
      <Finder search={search} notice={notice} tell={tell} onLanguage={choose} />
    </LanguageProvider>
  );
}

type FinderProps = {
  search: Search;
  notice: Notice | null;
  tell: (notice: Notice | null) => void;
  onLanguage: (language: Language) => void;
};

function Finder({ search, notice, tell, onLanguage }: FinderProps) {
  const speech = useLanguage();
  const { text, number } = speech;
  const { list, status, problem } = useSyncExternalStore(search.subscribe, () => search.view);
  const [typed, setTyped] = useState("");
  const [selected, setSelected] = useState(0);
  const focusField = useRef<() => void>(null);
  /** Done when there is an answer to everything that was typed. */
  const answered = useRef<Promise<void>>(null);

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
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.ctrlKey && event.key === "f") focusField.current?.();
    };
    // The browser's own menu has nothing for a file explorer. In the field it can copy and paste
    const onMenu = (event: MouseEvent) => {
      if (!(event.target instanceof HTMLInputElement)) event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("contextmenu", onMenu);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("contextmenu", onMenu);
    };
  }, []);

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
    setTyped(typed);
    setSelected(0);
    tell(null);
    answered.current = search.type(typed);
  };

  const attempt = useCallback(
    async (work: (path: string) => Promise<void>, { path, name }: Item) => {
      tell(null);
      await work(path).catch((reason: NotOpened) =>
        tell((text) => {
          if (reason === "gone") return text.gone(name);
          if (reason === "too_long") return text.tooLong(name);
          return text.refused(name, reason.refused);
        }),
      );
    },
    [tell],
  );
  const open = useCallback((item: Item) => attempt(api.open, item), [attempt]);
  const showInFolder = useCallback((item: Item) => attempt(api.showInFolder, item), [attempt]);
  const start = async () => {
    tell(null);
    await api.startService().catch(() => tell((text) => text.notStarted));
    search.check();
  };

  /** Whoever types fast presses Enter before the rows are there, and must not get an older one. */
  const openSelected = async (open: (item: Item) => void) => {
    await answered.current;
    const item = search.row(selected);
    if (item) open(item);
  };

  const total = list?.found.total ?? 0;
  const onKeyDown = (event: KeyboardEvent) => {
    const steps: Record<string, number> = {
      ArrowDown: 1,
      ArrowUp: -1,
      PageDown: PAGE_OF_ROWS,
      PageUp: -PAGE_OF_ROWS,
    };
    const step = steps[event.key];
    if (step) {
      setSelected(Math.max(0, Math.min(total - 1, selected + step)));
    } else if (event.key === "Enter") {
      openSelected(event.ctrlKey ? showInFolder : open);
    } else if (event.key === "Escape" && typed) {
      type("", event.timeStamp);
    } else {
      return;
    }
    event.preventDefault();
  };

  const measured = meter?.result();
  const trouble = problem && <Trouble problem={problem} onStart={start} />;
  return (
    <div className="flex h-full flex-col bg-body-tint">
      <TitleBar>
        <SearchField
          focus={focusField}
          typed={typed}
          selectedRow={total > 0 ? rowId(selected) : undefined}
          onType={type}
          onKeyDown={onKeyDown}
        />
        <div data-tauri-drag-region className="h-full flex-1" />
        <SettingsMenu onLanguage={onLanguage} />
      </TitleBar>
      <main className="relative mx-3 mb-3 flex min-h-0 flex-1 flex-col overflow-hidden rounded-pane border border-accent bg-sheet">
        {!list && (trouble ? <div className="m-auto p-6">{trouble}</div> : <Start />)}
        {list && total > 0 && (
          <ResultList
            search={search}
            list={list}
            selected={selected}
            onSelect={setSelected}
            onOpen={open}
            onShowInFolder={showInFolder}
          />
        )}
        {list && total === 0 && (
          <p className="m-auto max-w-120 p-6 text-center">
            {list.found.state === "up_to_date"
              ? text.nothingFound(list.query.trim())
              : describe(speech, 0, list.found.state)}
          </p>
        )}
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
        {(list || !trouble) && (
          <footer className="flex min-h-9.5 shrink-0 items-center gap-2 border-edge border-t px-5 py-1.5 text-ink-2 text-second">
            {trouble ?? (
              <StatusLine status={status}>
                {measured && (
                  <span className="ml-auto tabular-nums">
                    {`${measured.last} ms, 95% of ${measured.keys} keys within ${measured.most} ms`}
                  </span>
                )}
              </StatusLine>
            )}
          </footer>
        )}
      </main>
    </div>
  );
}
