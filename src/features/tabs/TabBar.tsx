import { FolderSimpleIcon, MagnifyingGlassIcon, PlusIcon, XIcon } from "@phosphor-icons/react";
import { useEffect, useRef } from "react";
import { useLanguage } from "../../lib/language";
import { useNames } from "../../lib/names";
import { useView } from "../../lib/store";
import type { Pane } from "../browse/pane";
import type { Tab, Tabs } from "./tabs";

type TabBarProps = { tabs: Tabs; onAdd: () => void; onClose: (tab: number) => void };

export function TabBar({ tabs, onAdd, onClose }: TabBarProps) {
  const { text } = useLanguage();
  const { tabs: all, at } = useView(tabs);
  return (
    <div className="glass flex h-9 min-w-0 items-center rounded-control p-1">
      <div
        role="tablist"
        aria-label={text.tabs}
        className="flex min-w-0 overflow-x-auto [scrollbar-width:none]"
      >
        {all.map((tab, place) => (
          <TabButton
            key={tab.id}
            pane={tab.panes[tab.active] as Pane}
            tab={tab}
            isOn={place === at}
            onShow={tabs.goTo}
            onClose={onClose}
          />
        ))}
      </div>
      <button
        type="button"
        aria-label={text.newTab}
        title={text.newTab}
        onClick={onAdd}
        className="grid h-7 w-8 shrink-0 place-items-center rounded-row hover:bg-row-hover active:bg-row-on"
      >
        <PlusIcon size={16} />
      </button>
    </div>
  );
}

type TabButtonProps = {
  tab: Tab;
  /** The tab is called after its active pane. */
  pane: Pane;
  isOn: boolean;
  onShow: (tab: number) => void;
  onClose: (tab: number) => void;
};

function TabButton({ tab, pane, isOn, onShow, onClose }: TabButtonProps) {
  const { text } = useLanguage();
  const { step } = useView(pane);
  const [place] = useNames([step.folder]);
  const query = step.query.trim();
  const Kind = query ? MagnifyingGlassIcon : FolderSimpleIcon;
  const box = useRef<HTMLDivElement>(null);
  // With many tabs, some of them don't fit
  useEffect(() => {
    if (!isOn) return;
    const show = () => box.current?.scrollIntoView({ inline: "nearest" });
    show();
    window.addEventListener("resize", show);
    return () => window.removeEventListener("resize", show);
  }, [isOn]);
  return (
    <div
      ref={box}
      data-tab={isOn ? undefined : tab.id}
      data-drop={query ? undefined : step.folder}
      className={`flex h-7 max-w-52 shrink items-center rounded-row data-target:bg-row-on ${isOn ? "min-w-24 bg-sheet font-semibold" : "min-w-9 hover:bg-row-hover"}`}
    >
      <button
        type="button"
        role="tab"
        aria-selected={isOn}
        title={query || step.folder}
        onClick={() => onShow(tab.id)}
        className={`flex h-full min-w-0 flex-1 items-center gap-2 rounded-row pl-2.5 ${isOn ? "pr-1" : "pr-3"}`}
      >
        <Kind size={16} className="shrink-0" />
        <span className="truncate">{query || place?.name}</span>
      </button>
      {isOn && (
        <button
          type="button"
          aria-label={text.closeTab}
          title={text.closeTab}
          onClick={() => onClose(tab.id)}
          className="mr-1 grid size-5 shrink-0 place-items-center rounded-row hover:bg-row-hover"
        >
          <XIcon size={12} />
        </button>
      )}
    </div>
  );
}
