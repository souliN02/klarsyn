import { CaretDownIcon, CaretUpIcon } from "@phosphor-icons/react";
import { defaultRangeExtractor, type Range, useVirtualizer } from "@tanstack/react-virtual";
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
import type { Entry } from "../../lib/rust/Entry";
import type { Sorting } from "../../lib/rust/Sorting";
import { useView } from "../../lib/store";
import type { Command } from "../actions/commands";
import { nextSorting, type Sortable } from "../actions/menu";
import type { Drag } from "../drag/drag";
import type { Where } from "../tabs/tabs";
import { enterDoes } from "./keys";
import { type Line, layout, MOST_ROWS } from "./layout";
import type { List, Naming } from "./list";
import { NameField } from "./NameField";
import { COLUMNS, Row } from "./Row";
import { isSelected, only, rowsOf } from "./selection";

/** The header and the names of the columns float over the rows, so the first ones start below. */
const UNDER_HEADER = 80;
const MARGIN = 8;
/** As high as the pill with the space around it, so the last rows can be scrolled out from under it. */
const PILL = 52;

/** With two panes there are two lists, and each has its own number. */
export const rowId = (list: number, row: number) => `file-${list}-${row}`;

type FileListProps = {
  list: List;
  /** The box that scrolls and that the keys go to. */
  box: RefObject<HTMLDivElement | null>;
  /** Something floats over the end of the list. */
  hasPill: boolean;
  onOpen: (entry: Entry, where: Where) => void;
  onDo: (command: Command) => void;
  onSort: (sorting: Sorting) => void;
  onSaveName: (list: List, since?: number, naming?: Naming) => void;
  drag: Drag;
  onGiveUpName: () => void;
};

export function FileList(props: FileListProps) {
  const { list, box, hasPill, onOpen, onDo, onSort, onSaveName, drag, onGiveUpName } = props;
  const { text } = useLanguage();
  const view = useView(list);
  const { rows, found, source, cursor, selection, naming, scroll, reveal } = view;
  const lines = useMemo(() => layout(rows, found), [rows, found]);
  // The file with the cursor is the one that gets a name. Its row stays when it is scrolled away, or
  // the field would lose the keys
  const kept = naming ? lines.lineOf(cursor) : undefined;
  const withKept = (range: Range) => {
    const shown = defaultRangeExtractor(range);
    const isThere = kept === undefined || kept >= range.count || shown.includes(kept);
    return isThere ? shown : [...shown, kept].sort((a, b) => a - b);
  };
  const virtual = useVirtualizer({
    count: lines.lines,
    getScrollElement: () => box.current,
    estimateSize: lines.heightOf,
    getItemKey: lines.keyOf,
    overscan: 10,
    paddingStart: UNDER_HEADER,
    scrollPaddingStart: UNDER_HEADER,
    paddingEnd: hasPill ? PILL : MARGIN,
    scrollPaddingEnd: hasPill ? PILL : MARGIN,
    rangeExtractor: withKept,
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

  const onScreen = shown
    .filter(({ index }) => index !== kept)
    .map(({ index }) => lines.at(index))
    .filter((line) => line.is === "row");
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
    // What is typed in a name is for that field
    if (event.target instanceof HTMLInputElement) return;
    if (event.key === "Enter" && !event.altKey) {
      if (!event.repeat) onDo(enterDoes(event));
    } else if (!list.press(event.nativeEvent)) return;
    event.preventDefault();
  };
  const onPress = (event: MouseEvent, row: number) => {
    const entry = list.row(row);
    if (!entry) return;
    drag.press(event, () => {
      const { list: number, selection } = list.view;
      const isOneOfThem = isSelected(selection, entry.id);
      list.point(row);
      return { rows: rowsOf(number, isOneOfThem ? selection : only([entry.id])) };
    });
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
        onFocus={(event) => {
          if (!(event.target instanceof HTMLInputElement)) box.current?.focus();
        }}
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
            // The row with the field can be far away from the ones that are loaded
            const entry = index === kept ? list.current() : list.row(line.row);
            const named = naming && naming.id === entry?.id ? naming : undefined;
            const isSaving = named?.state === "saving";
            return (
              <Row
                key={entry?.id ?? `row ${line.row}`}
                id={rowId(view.list, line.row)}
                kind={found ? "result" : "file"}
                row={line.row}
                rows={rows}
                top={start}
                height={size}
                entry={entry && isSaving ? { ...entry, name: named.typed, marks: [] } : entry}
                field={
                  named && !isSaving ? (
                    <NameField
                      list={list}
                      naming={named}
                      isFolder={entry?.is_folder ?? false}
                      onSave={onSaveName}
                      onGiveUp={onGiveUpName}
                    />
                  ) : undefined
                }
                isSelected={entry !== undefined && isSelected(selection, entry.id)}
                hasCursor={line.row === cursor}
                isStill={!virtual.isScrolling}
                onSelect={list.select}
                onPress={onPress}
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
  column: Sortable;
  view: List["view"];
  onSort: (sorting: Sorting) => void;
};

function ColumnName({ column, view, onSort }: ColumnNameProps) {
  const { text } = useLanguage();
  const { sorting, found } = view;
  const isOn = sorting.by === column;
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
      onClick={() => onSort(nextSorting(view, column))}
      className={`flex h-6 min-w-0 items-center gap-1 rounded-row enabled:hover:text-ink disabled:opacity-55 ${look[column]} ${isOn ? "text-ink" : ""}`}
    >
      {text[column]}
      {isOn && <Direction size={12} />}
    </button>
  );
}
