import {
  type KeyboardEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { SettingsMenu } from "./components/SettingsMenu";
import { TitleBar } from "./components/TitleBar";
import type { Actions } from "./features/actions/actions";
import { ContextMenu, type Opening } from "./features/actions/ContextMenu";
import { type Command, commands } from "./features/actions/commands";
import { JobNews, JobPill } from "./features/actions/JobPill";
import { menuFor, nextSorting } from "./features/actions/menu";
import { QuestionDialog } from "./features/actions/QuestionDialog";
import { rowId } from "./features/browse/FileList";
import { enterDoes, shortcut, type Way } from "./features/browse/keys";
import { isSearch } from "./features/browse/list";
import { PaneView } from "./features/browse/PaneView";
import type { Pane } from "./features/browse/pane";
import { Sidebar } from "./features/browse/Sidebar";
import { DragLabel } from "./features/drag/DragLabel";
import type { Drag } from "./features/drag/drag";
import { meter } from "./features/search/meter";
import { SearchField } from "./features/search/SearchField";
import { MeterLine, StatusLine, Trouble } from "./features/search/StatusLine";
import type { Service } from "./features/search/service";
import { TabBar } from "./features/tabs/TabBar";
import { shownIn, type Tabs, type Where } from "./features/tabs/tabs";
import * as api from "./lib/api";
import { LanguageProvider, useLanguage } from "./lib/language";
import type { Entry } from "./lib/rust/Entry";
import type { Settings } from "./lib/rust/Settings";
import type { Sorting } from "./lib/rust/Sorting";
import type { Choices } from "./lib/settings";
import { useView } from "./lib/store";

/** How often the window asks how complete the index is. */
const CHECK = 1000;
/** In the search field these keys lead to the list. */
const TO_THE_LIST = ["ArrowDown", "ArrowUp", "PageDown", "PageUp"];
/** Only one pane is on the screen then. PaneView hides the other one. */
const narrow = window.matchMedia("(width < 900px)");
const onNarrow = (tell: () => void) => {
  narrow.addEventListener("change", tell);
  return () => narrow.removeEventListener("change", tell);
};

type WindowProps = {
  tabs: Tabs;
  choices: Choices;
  service: Service;
  actions: Actions;
  drag: Drag;
};

export function App({ onDrawn, ...props }: WindowProps & { onDrawn: () => void }) {
  const { settings } = useView(props.choices);
  useEffect(onDrawn, [onDrawn]);
  return (
    <LanguageProvider language={settings.language}>
      <Window {...props} />
    </LanguageProvider>
  );
}

function Window({ tabs, choices, service, actions, drag }: WindowProps) {
  const { text } = useLanguage();
  useView(tabs);
  const { tab, pane } = tabs;
  const { step } = useView(pane);
  const { settings } = useView(choices);
  const { status, problem } = useView(service);
  const { list, rows, cursor, found } = useView(pane.results);
  const isNarrow = useSyncExternalStore(onNarrow, () => narrow.matches);
  // Not all of it, because how far the jobs are changes all the time
  const hasPill = useSyncExternalStore(actions.subscribe, () => actions.view.slow.length > 0);
  const [menu, setMenu] = useState<Opening | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const hasCode = useHasCode(menu !== null);
  const giveKeys = useCallback(() => tabs.pane.giveKeys(), [tabs]);
  const focusField = useRef<() => void>(null);
  const isShowingResults = pane.list === pane.results;
  const isWalked = found?.walked != null;

  useEffect(() => {
    const check = () => {
      if (document.visibilityState === "visible") service.check();
    };
    check();
    const timer = setInterval(check, CHECK);
    document.addEventListener("visibilitychange", check);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", check);
    };
  }, [service]);

  // The search has noticed first that the service is gone, so the window says it at once
  useEffect(() => {
    if (isWalked) service.check();
  }, [isWalked, service]);

  const addTab = useCallback(() => {
    tabs.add(tabs.pane.view.step.folder);
    focusField.current?.();
  }, [tabs]);
  const open = useCallback(
    async (entry: Entry, where: Where) => {
      await tabs.open(entry, where);
      if (where === "other_pane" && narrow.matches) tabs.switchPane();
    },
    [tabs],
  );
  const doing = useMemo(
    () => commands({ api, tabs, actions, text, open }),
    [tabs, actions, text, open],
  );
  const closeTab = useCallback(
    (id: number) => {
      if (!tabs.close(id)) api.closeWindow();
    },
    [tabs],
  );

  useEffect(() => {
    const search = (everywhere: boolean) => {
      tabs.pane.searchIn(everywhere);
      focusField.current?.();
    };
    const does: Record<Way | Command, () => void> = {
      ...doing,
      back: () => tabs.pane.back(),
      forward: () => tabs.pane.forward(),
      up: () => tabs.pane.up(),
      search: () => search(true),
      search_here: () => search(false),
      address: () => tabs.pane.typeAddress(true),
      new_tab: addTab,
      close_tab: () => closeTab(tabs.tab.id),
      reopen_tab: tabs.reopen,
      next_tab: () => tabs.step(1),
      previous_tab: () => tabs.step(-1),
      one_pane: tabs.unsplit,
      two_panes: tabs.split,
      switch_pane: tabs.switchPane,
    };
    const onKey = (event: globalThis.KeyboardEvent) => {
      const wanted = shortcut(event, event.target instanceof HTMLInputElement);
      if (!wanted) return;
      // The keys are on a tab, a folder in the sidebar or a button, and not on the files
      const isOnButton = event.target instanceof Element && event.target.closest("button");
      if (isOnButton && (wanted === "recycle" || wanted === "delete")) return;
      event.preventDefault();
      // While a question is open, nothing behind it may change
      if (actions.view.asked) return;
      const isForFiles = wanted in doing;
      const { list } = tabs.pane;
      if (event.target instanceof HTMLInputElement && list.view.naming) {
        // Whoever goes somewhere else has finished typing the name
        if (isForFiles) return;
        actions.saveName(list);
      }
      // A key that is held down does this once, or it would go on with the next files
      if (!event.repeat || !isForFiles) does[wanted]();
    };
    // Many mice have two buttons on the side for this
    const onMouse = (event: MouseEvent) => {
      const way = event.button === 3 ? "back" : event.button === 4 ? "forward" : undefined;
      if (!way || actions.view.asked) return;
      actions.saveName(tabs.pane.list);
      does[way]();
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
  }, [tabs, actions, doing, addTab, closeTab]);

  const type = (typed: string, time: number) => {
    // The target is for two letters or more. One letter finds half of all files
    if (typed.trim().length > 1) meter?.pressed(time);
    pane.type(typed);
  };

  const sort = (pane: Pane, sorting: Sorting) => {
    if (pane.list === pane.results) {
      pane.sort(sorting);
      return;
    }
    const { folder } = pane.view.step;
    choices.sort(folder, sorting);
    pane.folder.arrange(choices.arrangement(folder));
    pane.giveKeys();
  };

  const openMenu = (x: number, y: number, isByKey: boolean) => {
    const { list } = tabs.pane;
    const choices = menuFor(list.view, list.current(), hasCode);
    setMenu({ x, y, isByKey, choices, view: list.view });
  };
  /** The keys go back to the list first, because a new name takes them from there. */
  const leaveMenu = () => {
    closeMenu();
    giveKeys();
  };

  const onFieldKey = (event: KeyboardEvent) => {
    if (event.key === "Enter" && !event.altKey && isSearch(step)) {
      if (!event.repeat) doing[enterDoes(event)]();
    } else if (event.key === "Escape" && step.query) {
      type("", event.timeStamp);
    } else if (event.key === "Escape") {
      pane.giveKeys();
    } else if (TO_THE_LIST.includes(event.key) && !event.altKey) {
      pane.list.press(event.nativeEvent);
      pane.giveKeys();
    } else {
      return;
    }
    event.preventDefault();
  };

  const change = (change: Partial<Settings>) => {
    choices.change(change);
    if (change.pinned) return;
    for (const { folder } of tabs.view.tabs.flatMap(({ panes }) => panes)) {
      folder.arrange(choices.arrangement(folder.view.source.folder));
    }
  };

  const start = async () => {
    pane.tell(null);
    await api.startService().catch(() => pane.tell((text) => text.notStarted));
    service.check();
  };

  return (
    <div className="flex h-full flex-col bg-body-tint">
      <TitleBar>
        <TabBar tabs={tabs} onAdd={addTab} onClose={closeTab} />
        <div data-tauri-drag-region className="h-full min-w-6 flex-1" />
        <SearchField
          focus={focusField}
          typed={step.query}
          list={`list-${list}`}
          selectedRow={isShowingResults && rows > 0 ? rowId(list, cursor) : undefined}
          everywhere={step.everywhere}
          onEverywhere={problem ? undefined : pane.searchIn}
          onType={type}
          onKeyDown={onFieldKey}
          onPasteFiles={doing.paste}
        />
        <SettingsMenu onLanguage={(language) => choices.change({ language })} />
      </TitleBar>
      <main className="flex min-h-0 flex-1 gap-3 px-3 pb-3">
        <Sidebar
          pinned={settings.pinned}
          current={isShowingResults ? null : step.folder}
          onOpen={(path) => pane.open(path)}
        />
        {shownIn(tab).map((shown, at, all) => (
          <PaneView
            key={`${tab.id} ${tab.panes.indexOf(shown)}`}
            pane={shown}
            choices={choices}
            isActive={shown === pane}
            onActivate={tabs.activate}
            onOpen={open}
            onDo={(command) => doing[command]()}
            onMenu={openMenu}
            onSort={sort}
            onSaveName={actions.saveName}
            drag={drag}
            onChange={change}
            onSwitch={tab.isSplit ? tabs.switchPane : undefined}
            // At the bottom right of the window
            pill={
              hasPill && (isNarrow ? shown === pane : at === all.length - 1) ? (
                <JobPill actions={actions} onStop={giveKeys} />
              ) : null
            }
          >
            {shown === pane && (
              <div
                className={`flex min-w-0 items-center gap-2 ${isShowingResults ? "" : "ml-auto"}`}
              >
                {problem ? (
                  <Trouble problem={problem} onStart={start} />
                ) : (
                  <StatusLine status={status}>{meter && <MeterLine list={list} />}</StatusLine>
                )}
              </div>
            )}
          </PaneView>
        ))}
      </main>
      <DragLabel drag={drag} />
      <JobNews actions={actions} />
      <QuestionDialog actions={actions} onDone={giveKeys} />
      {menu && (
        <ContextMenu
          key={`${menu.x} ${menu.y}`}
          {...menu}
          onDo={(command) => {
            leaveMenu();
            doing[command]();
          }}
          onSort={(column) => {
            leaveMenu();
            sort(pane, nextSorting(pane.list.view, column));
          }}
          onClose={closeMenu}
        />
      )}
    </div>
  );
}

/** Asked before the menu needs it, so nothing has to be added to one that is open. */
function useHasCode(isOpen: boolean) {
  const [hasCode, setHasCode] = useState(false);
  useEffect(() => {
    if (!isOpen) api.hasCode().then(setHasCode);
  }, [isOpen]);
  return hasCode;
}
