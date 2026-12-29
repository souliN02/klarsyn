import { type KeyboardEvent, useCallback, useEffect, useRef } from "react";
import { SettingsMenu } from "./components/SettingsMenu";
import { TitleBar } from "./components/TitleBar";
import { rowId, whereTo } from "./features/browse/FileList";
import { type Shortcut, shortcut } from "./features/browse/keys";
import { isSearch } from "./features/browse/list";
import { PaneView } from "./features/browse/PaneView";
import { Sidebar } from "./features/browse/Sidebar";
import { meter } from "./features/search/meter";
import { SearchField } from "./features/search/SearchField";
import { MeterLine, StatusLine, Trouble } from "./features/search/StatusLine";
import type { Service } from "./features/search/service";
import { TabBar } from "./features/tabs/TabBar";
import { shownIn, type Tabs, type Where } from "./features/tabs/tabs";
import * as api from "./lib/api";
import { LanguageProvider } from "./lib/language";
import type { Entry } from "./lib/rust/Entry";
import type { Settings } from "./lib/rust/Settings";
import type { Choices } from "./lib/settings";
import { useView } from "./lib/store";

/** How often the window asks how complete the index is. */
const CHECK = 1000;
/** In the search field these keys lead to the list. */
const TO_THE_LIST = ["ArrowDown", "ArrowUp", "PageDown", "PageUp"];
/** Only one pane is on the screen then. PaneView hides the other one. */
const isNarrow = () => window.matchMedia("(width < 900px)").matches;

type WindowProps = { tabs: Tabs; choices: Choices; service: Service };

export function App({ onDrawn, ...props }: WindowProps & { onDrawn: () => void }) {
  const { settings } = useView(props.choices);
  useEffect(onDrawn, [onDrawn]);
  return (
    <LanguageProvider language={settings.language}>
      <Window {...props} />
    </LanguageProvider>
  );
}

function Window({ tabs, choices, service }: WindowProps) {
  useView(tabs);
  const { tab, pane } = tabs;
  const { step } = useView(pane);
  const { settings } = useView(choices);
  const { status, problem } = useView(service);
  const { list, rows, cursor, found } = useView(pane.results);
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
      if (where === "other_pane" && isNarrow()) tabs.switchPane();
    },
    [tabs],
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
    const does: Record<Shortcut, () => void> = {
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
      event.preventDefault();
      does[wanted]();
    };
    // Many mice have two buttons on the side for this
    const onMouse = (event: MouseEvent) => {
      if (event.button === 3) does.back();
      else if (event.button === 4) does.forward();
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
  }, [tabs, addTab, closeTab]);

  const type = (typed: string, time: number) => {
    // The target is for two letters or more. One letter finds half of all files
    if (typed.trim().length > 1) meter?.pressed(time);
    pane.type(typed);
  };

  const openChosen = async (where: Where) => {
    const entry = await pane.chosen();
    if (entry) open(entry, where);
  };

  const onFieldKey = (event: KeyboardEvent) => {
    if (event.key === "Enter" && isSearch(step)) {
      openChosen(whereTo(event));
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
        />
        <SettingsMenu onLanguage={(language) => choices.change({ language })} />
      </TitleBar>
      <main className="flex min-h-0 flex-1 gap-3 px-3 pb-3">
        <Sidebar
          pinned={settings.pinned}
          current={isShowingResults ? null : step.folder}
          onOpen={(path) => pane.open(path)}
        />
        {shownIn(tab).map((shown) => (
          <PaneView
            key={`${tab.id} ${tab.panes.indexOf(shown)}`}
            pane={shown}
            choices={choices}
            isActive={shown === pane}
            onActivate={tabs.activate}
            onOpen={open}
            onChange={change}
            onSwitch={tab.isSplit ? tabs.switchPane : undefined}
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
    </div>
  );
}
