import { CaretDownIcon, CaretUpIcon } from "@phosphor-icons/react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  type KeyboardEvent,
  type MouseEvent,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
} from "react";
import { useLanguage } from "../../lib/language";
import type { Column } from "../../lib/rust/Column";
import type { Entry } from "../../lib/rust/Entry";
import type { Sorting } from "../../lib/rust/Sorting";
import { useView } from "../../lib/store";
import type { Where } from "../tabs/tabs";
import { type Line, layout, MOST_ROWS } from "./layout";
import { BEST_FIRST, type List } from "./list";
import { COLUMNS, Row } from "./Row";
import { isSelected } from "./selection";

/** The header and the names of the columns float over the rows, so the first ones start below. */
const UNDER_HEADER = 80;
const MARGIN = 8;

/** With two panes there are two lists, and each has its own number. */
export const rowId = (list: number, row: number) => `file-${list}-${row}`;

/** Where Enter opens something. The search field has the same keys. */
export const whereTo = ({ ctrlKey, shiftKey }: Pick<KeyboardEvent, "ctrlKey" | "shiftKey">) =>
  shiftKey ? "other_pane" : ctrlKey ? "new_tab" : "here";

type FileListProps = {
  list: List;
  /** The box that scrolls and that the keys go to. */
  box: RefObject<HTMLDivElement | null>;
  onOpen: (entry: Entry, where: Where) => void;
  onSort: (sorting: Sorting) => void;
};

export function FileList({ list, box, onOpen, onSort }: FileListProps) {
  const { text } = useLanguage();
  const view = useView(list);
  const { rows, found, source, cursor, selection, scroll, reveal } = view;
  const lines = useMemo(() => layout(rows, found), [rows, found]);
  const virtual = useVirtualizer({
    count: lines.lines,
    getScrollElement: () => box.current,
    estimateSize: lines.heightOf,
    getItemKey: lines.keyOf,
    overscan: 10,
    paddingStart: UNDER_HEADER,
    scrollPaddingStart: UNDER_HEADER,
    paddingEnd: MARGIN,
    scrollPaddingEnd: MARGIN,
    initialOffset: () => list.top,
  });
  const shown = virtual.getVirtualItems();

  // Before anything is painted, or the rows would jump when something above them changes
  useLayoutEffect(() => {
    if (box.current) box.current.scrollTop = list.top;
  }, [list, box, scroll]);

  // Only when somebody goes to a row, and not when the list is put on the screen again
  const revealed = useRef(reveal);
  useEffect(() => {
    if (reveal === revealed.current) return;
    revealed.current = reveal;
    // With the first row comes the heading above it
    const line = reveal.row === 0 ? 0 : lines.lineOf(reveal.row);
    virtual.scrollToIndex(line, { align: "auto" });
  }, [reveal, virtual, lines]);

  const onScreen = shown.map(({ index }) => lines.at(index)).filter((line) => line.is === "row");
  const first = onScreen[0]?.row;
  const last = onScreen.at(-1)?.row;
  useEffect(() => {
    if (first !== undefined && last !== undefined) list.need(first, last);
  }, [list, first, last, view.list, scroll]);

  useEffect(() => {
    const height = (virtual.scrollRect?.height ?? 0) - UNDER_HEADER;
    list.page = Math.max(1, Math.floor(height / lines.rowHeight) - 1);
  });

  const onKeyDown = (event: KeyboardEvent) => {
    const entry = list.current();
    if (event.key === "Enter" && !event.altKey && entry) onOpen(entry, whereTo(event));
    else if (!list.press(event.nativeEvent)) return;
    event.preventDefault();
  };
  const onEmptySpace = (event: MouseEvent) => {
    if (event.target instanceof Element && !event.target.closest("[role=option]")) {
      list.selectNothing();
    }
  };

  return (
    <>
      <div
        className={`${COLUMNS[found ? "result" : "file"]} absolute inset-x-2 top-13 z-10 h-6 text-ink-2 text-second`}
      >
        <span />
        <ColumnName column="name" view={view} onSort={onSort} />
        {found && <span />}
        <ColumnName column="modified" view={view} onSort={onSort} />
        <ColumnName column="size" view={view} onSort={onSort} />
      </div>
      <div
        ref={box}
        id={`list-${view.list}`}
        role="listbox"
        aria-label={found ? text.resultsFor(source.query.trim()) : text.filesIn}
        aria-multiselectable
        aria-activedescendant={rows > 0 ? rowId(view.list, cursor) : undefined}
        tabIndex={0}
        // A row that was clicked takes the keys with it when it is scrolled away, so the list has them
        onFocus={() => box.current?.focus()}
        onKeyDown={onKeyDown}
        onClick={onEmptySpace}
        onScroll={(event) => {
          list.top = event.currentTarget.scrollTop;
        }}
        className="group/list pane-scroll flex-1 overflow-y-scroll outline-none"
      >
        <div role="presentation" className="relative" style={{ height: virtual.getTotalSize() }}>
          {shown.map(({ index, start, size }) => {
            const line = lines.at(index);
            if (line.is !== "row") {
              return <Heading key={line.is} line={line} top={start} height={size} rows={rows} />;
            }
            const entry = list.row(line.row);
            return (
              <Row
                key={entry?.id ?? `row ${line.row}`}
                id={rowId(view.list, line.row)}
                kind={found ? "result" : "file"}
                row={line.row}
                rows={rows}
                top={start}
                height={size}
                entry={entry}
                isSelected={entry !== undefined && isSelected(selection, entry.id)}
                hasCursor={line.row === cursor}
                isStill={!virtual.isScrolling}
                onSelect={list.select}
                onOpen={onOpen}
              />
            );
          })}
        </div>
      </div>
    </>
  );
}

type HeadingProps = {
  line: Exclude<Line, { is: "row" }>;
  top: number;
  height: number;
  rows: number;
};

/** Stands between the rows: what follows it, or that there is more than the list can show. */
function Heading({ line, top, height, rows }: HeadingProps) {
  const { text, number } = useLanguage();
  return (
    <div
      role="presentation"
      style={{ top, height }}
      className="absolute right-3 left-5 flex items-end justify-between gap-3 pb-1.5 text-second"
    >
      {line.is === "end" ? (
        <span className="truncate text-ink-2">
          {rows > MOST_ROWS
            ? text.moreInFolder(number(MOST_ROWS))
            : text.moreThanShown(number(rows))}
        </span>
      ) : (
        <>
          <span className="truncate font-semibold">
            {line.is === "names" ? text.names : text.systemFolders}
          </span>
          <span className="shrink-0 text-ink-2">{text.files(line.files, number(line.files))}</span>
        </>
      )}
    </div>
  );
}

type ColumnNameProps = {
  column: Exclude<Column, "best">;
  view: List["view"];
  onSort: (sorting: Sorting) => void;
};

function ColumnName({ column, view, onSort }: ColumnNameProps) {
  const { text } = useLanguage();
  const { sorting, found } = view;
  const isOn = sorting.by === column;
  // The newest and the largest files are what people look for
  const first = column !== "name";
  const next = { by: column, descending: isOn ? !sorting.descending : first };
  const isDone = found !== null && isOn && sorting.descending !== first;
  const Direction = sorting.descending ? CaretDownIcon : CaretUpIcon;
  const look = {
    name: "",
    modified: "@max-[330px]:hidden",
    size: "justify-end @max-[400px]:hidden",
  };
  return (
    <button
      type="button"
      title={found?.is_cut ? text.tooManyToSort : text.sortBy(text[column])}
      aria-pressed={isOn}
      disabled={found?.is_cut}
      // The third click on a column of results puts the best ones first again
      onClick={() => onSort(isDone ? BEST_FIRST : next)}
      className={`flex h-6 min-w-0 items-center gap-1 rounded-row enabled:hover:text-ink disabled:opacity-55 ${look[column]} ${isOn ? "text-ink" : ""}`}
    >
      {text[column]}
      {isOn && <Direction size={12} />}
    </button>
  );
}
