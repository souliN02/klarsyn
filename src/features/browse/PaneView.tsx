import { WarningCircleIcon, XIcon } from "@phosphor-icons/react";
import { type ReactNode, useEffect, useRef } from "react";
import { type Speech, useLanguage } from "../../lib/language";
import { useNames } from "../../lib/names";
import type { Entry } from "../../lib/rust/Entry";
import type { Settings } from "../../lib/rust/Settings";
import type { Sorting } from "../../lib/rust/Sorting";
import type { Choices } from "../../lib/settings";
import { useView } from "../../lib/store";
import { describe, WalkLine } from "../search/StatusLine";
import type { Where } from "../tabs/tabs";
import { FileList } from "./FileList";
import type { ListView } from "./list";
import { PaneHeader } from "./PaneHeader";
import { type Pane, whyNot } from "./pane";
import { sizeOf } from "./selection";

/** How often it looks for changes in the folder. A new file must be there within half a second. */
const LOOK = 250;
/** While there is more to come, the rest should be there as soon as it can be. */
const LOOK_FOR_MORE = 50;

type PaneViewProps = {
  pane: Pane;
  choices: Choices;
  /** The keys go to this one. */
  isActive: boolean;
  onActivate: (pane: Pane) => void;
  onOpen: (entry: Entry, where: Where) => void;
  onChange: (change: Partial<Settings>) => void;
  /** Only with two panes. */
  onSwitch: (() => void) | undefined;
  /** How complete the index is. Only one of two panes has to say that. */
  children: ReactNode;
};

/** A folder or the results of a search, with everything that belongs to it. */
export function PaneView(props: PaneViewProps) {
  const { pane, choices, isActive, onActivate, onOpen, onChange, onSwitch, children } = props;
  const { text } = useLanguage();
  const { step, notice } = useView(pane);
  const { settings } = useView(choices);
  useView(pane.folder);
  useView(pane.results);
  const { list } = pane;
  const { rows, found, problem, source } = list.view;
  const query = source.query.trim();
  const isInFolder = !source.everywhere || found?.walked != null;
  const [searched] = useNames([source.folder]);
  const section = useRef<HTMLElement>(null);
  const box = useRef<HTMLDivElement>(null);

  // After whatever has put the list on the screen
  useEffect(() => {
    if (isActive && pane.takeKeys()) (box.current ?? section.current)?.focus();
  });

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    let isOver = false;
    const look = async () => {
      if (document.visibilityState === "visible") await pane.list.look();
      const wait = pane.list.view.isReading ? LOOK_FOR_MORE : LOOK;
      if (!isOver) timer = setTimeout(look, wait);
    };
    look();
    return () => {
      isOver = true;
      clearTimeout(timer);
    };
  }, [pane]);

  const sort = (sorting: Sorting) => {
    if (found) {
      pane.sort(sorting);
      return;
    }
    choices.sort(step.folder, sorting);
    pane.folder.arrange(choices.arrangement(step.folder));
    pane.giveKeys();
  };

  const results = isInFolder ? text.resultsIn(query, searched?.name ?? "") : text.resultsFor(query);
  return (
    <section
      ref={section}
      tabIndex={-1}
      aria-current={isActive}
      onMouseDownCapture={() => onActivate(pane)}
      onFocusCapture={() => onActivate(pane)}
      className={`@container relative flex min-w-0 flex-1 flex-col overflow-hidden rounded-pane border bg-sheet outline-none ${isActive ? "border-accent" : "border-edge max-[899px]:hidden"}`}
    >
      <PaneHeader
        pane={pane}
        title={found && results}
        settings={settings}
        onChange={onChange}
        onSwitch={onSwitch}
      />
      {rows > 0 && !problem ? (
        <FileList
          key={list === pane.results ? "results" : "folder"}
          list={list}
          box={box}
          onOpen={onOpen}
          onSort={sort}
        />
      ) : (
        <Emptiness
          view={list.view}
          query={query}
          folder={isInFolder ? searched?.name : undefined}
        />
      )}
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
            onClick={() => pane.tell(null)}
            className="grid size-5 place-items-center rounded-row hover:bg-row-hover"
          >
            <XIcon size={14} />
          </button>
        </div>
      )}
      <footer className="flex min-h-9.5 shrink-0 flex-wrap items-center gap-x-6 gap-y-1 border-edge border-t px-5 py-1.5 text-ink-2 text-second">
        <ListLine view={list.view} />
        {children}
      </footer>
    </section>
  );
}

/** Why there are no rows. */
function Emptiness(props: { view: ListView; query: string; folder: string | undefined }) {
  const speech = useLanguage();
  return <p className="m-auto max-w-120 p-6 text-center">{whyEmpty(speech, props)}</p>;
}

function whyEmpty(speech: Speech, props: { view: ListView; query: string; folder?: string }) {
  const { view, query, folder } = props;
  const { text, number } = speech;
  const { list, found, isReading, leftOut, problem } = view;
  if (problem) return whyNot(text, problem);
  if (!list || isReading) return "";
  // A folder with only hidden files isn't empty
  if (!found) return leftOut > 0 ? text.onlyHidden : text.emptyFolder;
  if (found.state !== "up_to_date") {
    return found.walked
      ? text.walking(number(found.walked.names))
      : describe(speech, 0, found.state);
  }
  return folder === undefined ? text.nothingFound(query) : text.nothingFoundIn(query, folder);
}

/** What there is in the list, also what isn't shown. */
function ListLine({ view }: { view: ListView }) {
  const { text, number } = useLanguage();
  const { rows, leftOut, isReading, found, problem, selection } = view;
  if (problem) return null;
  const selected = sizeOf(selection);
  const parts: string[] = [];
  if (!found) {
    if (isReading) return <span>{text.readingFolder}</span>;
    parts.push(text.items(rows, number(rows)));
    if (leftOut > 0) parts.push(text.leftOut(leftOut, number(leftOut)));
  }
  // The first result is always selected
  if (selected > (found ? 1 : 0)) parts.push(text.selected(number(selected)));
  return (
    <>
      <span role="status" className="sr-only">
        {found && text.files(found.total, number(found.total))}
      </span>
      {found?.walked && <WalkLine walked={found.walked} isDone={found.state === "up_to_date"} />}
      {found?.is_cut && <span>{text.bestOf(number(rows), number(found.total))}</span>}
      {parts.length > 0 && <span className="tabular-nums">{parts.join(", ")}</span>}
    </>
  );
}
