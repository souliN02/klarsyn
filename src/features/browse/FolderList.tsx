import { CaretDownIcon, CaretUpIcon } from "@phosphor-icons/react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  type KeyboardEvent,
  type MouseEvent,
  memo,
  type Ref,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from "react";
import { FileIcon } from "../../components/FileIcon";
import { useLanguage } from "../../lib/language";
import type { Column } from "../../lib/rust/Column";
import type { Entry } from "../../lib/rust/Entry";
import type { Sorting } from "../../lib/rust/Sorting";
import { useView } from "../../lib/store";
import { type Folder, type How, ROW } from "./folder";
import { isSelected } from "./selection";

/** The header and the names of the columns float over the rows, so the first ones start below. */
const UNDER_HEADER = 80;
const MARGIN = 8;
/** Browsers can't place things exactly in a list that is taller than 16.7 million pixels. */
const MOST_ROWS = 490_000;

const COLUMNS = "grid grid-cols-[20px_minmax(0,1fr)_96px_72px] items-center gap-x-2.5 px-3";

const rowId = (row: number) => `file-${row}`;

type FolderListProps = {
  folder: Folder;
  sorting: Sorting;
  /** Lets the keys go to the list. */
  focus: Ref<() => void>;
  onOpen: (entry: Entry) => void;
  onSort: (sorting: Sorting) => void;
};

export function FolderList({ folder, sorting, focus, onOpen, onSort }: FolderListProps) {
  const { text, number } = useLanguage();
  const view = useView(folder);
  const { rows, cursor, selection, scroll, reveal, list } = view;
  const box = useRef<HTMLDivElement>(null);
  const shownRows = Math.min(rows, MOST_ROWS);
  const virtual = useVirtualizer({
    count: shownRows,
    getScrollElement: () => box.current,
    estimateSize: () => ROW,
    overscan: 10,
    paddingStart: UNDER_HEADER,
    scrollPaddingStart: UNDER_HEADER,
    paddingEnd: rows > MOST_ROWS ? ROW : MARGIN,
    scrollPaddingEnd: MARGIN,
    initialOffset: () => folder.top,
  });
  const shown = virtual.getVirtualItems();
  useImperativeHandle(focus, () => () => box.current?.focus());

  // Before anything is painted, or the rows would jump when something above them changes
  useLayoutEffect(() => {
    if (box.current) box.current.scrollTop = folder.top;
  }, [folder, scroll]);

  // Only when somebody goes to a row, and not when the list is put on the screen again
  const revealed = useRef(reveal);
  useEffect(() => {
    if (reveal === revealed.current) return;
    revealed.current = reveal;
    virtual.scrollToIndex(reveal.row, { align: "auto" });
  }, [reveal, virtual]);

  const first = shown[0]?.index;
  const last = shown.at(-1)?.index;
  useEffect(() => {
    if (first !== undefined && last !== undefined) folder.need(first, last);
  }, [folder, first, last, list, scroll]);

  const onKeyDown = (event: KeyboardEvent) => {
    const page = Math.floor(((box.current?.clientHeight ?? 0) - UNDER_HEADER) / ROW) - 1;
    const entry = folder.current();
    if (event.key === "Enter" && !event.ctrlKey && !event.altKey && entry) onOpen(entry);
    else if (!folder.press(event.nativeEvent, Math.max(1, page))) return;
    event.preventDefault();
  };
  const onEmptySpace = (event: MouseEvent) => {
    if (event.target instanceof Element && !event.target.closest("[role=option]")) {
      folder.selectNothing();
    }
  };

  return (
    <>
      <div className={`${COLUMNS} absolute inset-x-2 top-13 z-10 h-6 text-ink-2 text-second`}>
        <span />
        {(["name", "modified", "size"] as const).map((column) => (
          <ColumnName
            key={column}
            column={column}
            label={text[column]}
            sorting={sorting}
            onSort={onSort}
          />
        ))}
      </div>
      <div
        ref={box}
        role="listbox"
        aria-label={text.filesIn}
        aria-multiselectable
        aria-activedescendant={rows > 0 ? rowId(cursor) : undefined}
        tabIndex={0}
        onKeyDown={onKeyDown}
        onClick={onEmptySpace}
        onScroll={(event) => {
          folder.top = event.currentTarget.scrollTop;
        }}
        className="group/list folder-scroll flex-1 overflow-y-scroll outline-none"
      >
        <div role="presentation" className="relative" style={{ height: virtual.getTotalSize() }}>
          {shown.map(({ index, start }) => {
            const entry = folder.row(index);
            return (
              <Row
                key={entry?.id ?? `row ${index}`}
                row={index}
                rows={rows}
                top={start}
                entry={entry}
                isSelected={entry !== undefined && isSelected(selection, entry.id)}
                hasCursor={index === cursor}
                isStill={!virtual.isScrolling}
                onSelect={folder.select}
                onOpen={onOpen}
              />
            );
          })}
          {rows > MOST_ROWS && (
            <p className="absolute inset-x-5 bottom-2 text-ink-2 text-second">
              {text.moreInFolder(number(MOST_ROWS))}
            </p>
          )}
        </div>
      </div>
    </>
  );
}

type ColumnNameProps = {
  column: Column;
  label: string;
  sorting: Sorting;
  onSort: (sorting: Sorting) => void;
};

function ColumnName({ column, label, sorting, onSort }: ColumnNameProps) {
  const { text } = useLanguage();
  const isOn = sorting.by === column;
  // The newest and the largest files are what people look for
  const descending = isOn ? !sorting.descending : column !== "name";
  const Direction = sorting.descending ? CaretDownIcon : CaretUpIcon;
  return (
    <button
      type="button"
      title={text.sortBy(label)}
      aria-pressed={isOn}
      onClick={() => onSort({ by: column, descending })}
      className={`flex h-6 items-center gap-1 rounded-row hover:text-ink ${column === "size" ? "justify-end" : ""} ${isOn ? "text-ink" : ""}`}
    >
      {label}
      {isOn && <Direction size={12} />}
    </button>
  );
}

type RowProps = {
  row: number;
  rows: number;
  top: number;
  entry: Entry | undefined;
  isSelected: boolean;
  hasCursor: boolean;
  isStill: boolean;
  onSelect: (row: number, how: How) => void;
  onOpen: (entry: Entry) => void;
};

const Row = memo(function Row(props: RowProps) {
  const { row, rows, top, entry, isSelected, hasCursor, isStill, onSelect, onOpen } = props;
  const { size, date } = useLanguage();
  const onClick = ({ ctrlKey, shiftKey }: MouseEvent) =>
    onSelect(row, shiftKey ? "range" : ctrlKey ? "toggle" : "only");
  const colour = isSelected ? "" : "text-ink-2";
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the list has the keyboard, and keys for all of this
    <div
      id={rowId(row)}
      role="option"
      aria-selected={isSelected}
      aria-setsize={rows}
      aria-posinset={row + 1}
      tabIndex={-1}
      title={entry?.name}
      style={{ top, height: ROW }}
      onClick={onClick}
      onDoubleClick={() => entry && onOpen(entry)}
      className={`${COLUMNS} absolute right-0 left-2 rounded-row ${isSelected ? "bg-row-on" : "hover:bg-row-hover"} ${hasCursor ? "outline-ink-2/60 -outline-offset-1 group-focus-visible/list:outline-1" : ""}`}
    >
      {!entry && <span className="col-start-2 h-3 w-2/5 rounded-mark bg-row-hover" />}
      {entry && (
        <>
          <span className={entry.is_hidden ? "opacity-55" : ""}>
            <FileIcon item={entry} isStill={isStill} />
          </span>
          <span className="truncate font-name">{entry.name}</span>
          <span className={`text-second tabular-nums ${colour}`}>{date(entry.modified)}</span>
          <span className={`text-right text-second tabular-nums ${colour}`}>
            {entry.is_folder ? "" : size(entry.size)}
          </span>
        </>
      )}
    </div>
  );
});
