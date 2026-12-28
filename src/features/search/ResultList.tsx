import { FolderOpenIcon } from "@phosphor-icons/react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { type MouseEvent, memo, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { useLanguage } from "../../lib/language";
import type { Item } from "../../lib/rust/Item";
import { FileIcon } from "./FileIcon";
import { HEADING, layout, ROW } from "./layout";
import type { Search, View } from "./search";

/** The header floats over the rows, so the first ones start below it. */
const UNDER_HEADER = 55;
const MARGIN = 8;

export const rowId = (row: number) => `result-${row}`;

type ResultListProps = {
  search: Search;
  list: NonNullable<View["list"]>;
  selected: number;
  onSelect: (row: number) => void;
  onOpen: (item: Item) => void;
  onShowInFolder: (item: Item) => void;
};

export function ResultList(props: ResultListProps) {
  const { search, list, selected, onSelect, onOpen, onShowInFolder } = props;
  const { text, number } = useLanguage();
  const box = useRef<HTMLDivElement>(null);
  const { total, in_system_folders } = list.found;
  const lines = useMemo(() => layout(total, in_system_folders), [total, in_system_folders]);
  const virtual = useVirtualizer({
    count: lines.lines,
    getScrollElement: () => box.current,
    estimateSize: (line) => (lines.at(line).is === "row" ? ROW : HEADING),
    overscan: 10,
    paddingStart: UNDER_HEADER,
    scrollPaddingStart: UNDER_HEADER,
    paddingEnd: MARGIN,
    scrollPaddingEnd: MARGIN,
  });
  const shown = virtual.getVirtualItems();

  // A new search starts at the top. The same one that is made again stays where it is
  useLayoutEffect(() => box.current?.scrollTo({ top: 0 }), [list.query]);
  // Not when the list is made again, or it would jump back while somebody scrolls through it
  useEffect(() => {
    if (selected > 0) virtual.scrollToIndex(lines.lineOf(selected), { align: "auto" });
  }, [selected]);

  const rows = shown.map((line) => lines.at(line.index)).filter((line) => line.is === "row");
  const first = rows[0]?.row;
  const last = rows.at(-1)?.row;
  // Another list needs its own rows, also when the same part of it is on the screen
  useEffect(() => {
    if (first !== undefined && last !== undefined) search.need(first, last);
  }, [search, first, last, list.id]);

  return (
    <>
      <h1 className="glass glass-over-content absolute inset-x-2 top-2 z-10 flex h-9.5 items-center truncate rounded-header px-4 font-semibold">
        {text.resultsFor(list.query.trim())}
      </h1>
      <div ref={box} className="pane-scroll flex-1 overflow-y-scroll" tabIndex={-1}>
        <div
          id="results"
          role="listbox"
          aria-label={text.resultsFor(list.query.trim())}
          tabIndex={-1}
          className="relative"
          style={{ height: virtual.getTotalSize() }}
        >
          {shown.map(({ index, start, size }) => {
            const line = lines.at(index);
            const place = { top: start, height: size };
            if (line.is === "row") {
              return (
                <Result
                  key={`row ${line.row}`}
                  row={line.row}
                  rows={total}
                  top={start}
                  item={search.row(line.row)}
                  isSelected={line.row === selected}
                  onSelect={onSelect}
                  onOpen={onOpen}
                  onShowInFolder={onShowInFolder}
                />
              );
            }
            return (
              <div
                key={line.is}
                role="presentation"
                style={place}
                className="absolute right-3 left-5 flex items-end justify-between pb-1.5 text-second"
              >
                {line.is === "end" ? (
                  <span className="text-ink-2">{text.moreThanShown(number(lines.rows))}</span>
                ) : (
                  <>
                    <span className="font-semibold">
                      {line.is === "names" ? text.names : text.systemFolders}
                    </span>
                    <span className="text-ink-2">{text.files(line.files, number(line.files))}</span>
                  </>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </>
  );
}

type ResultProps = Pick<ResultListProps, "onSelect" | "onOpen" | "onShowInFolder"> & {
  row: number;
  rows: number;
  top: number;
  item: Item | null | undefined;
  isSelected: boolean;
};

const Result = memo(function Result(props: ResultProps) {
  const { row, rows, top, item, isSelected, onSelect, onOpen, onShowInFolder } = props;
  const { text, size, date } = useLanguage();
  const showInFolder = (event: MouseEvent) => {
    event.stopPropagation();
    if (item) onShowInFolder(item);
  };
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the search field keeps the keyboard, and has a key for all of this
    <div
      id={rowId(row)}
      role="option"
      aria-selected={isSelected}
      aria-setsize={rows}
      aria-posinset={row + 1}
      tabIndex={-1}
      title={item?.path}
      style={{ top, height: ROW }}
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => onSelect(row)}
      onDoubleClick={() => item && onOpen(item)}
      className={`group absolute right-0 left-2 grid grid-cols-[20px_minmax(0,1fr)_28px_96px_72px] items-start gap-x-2.5 rounded-row px-3 pt-[7px] ${isSelected ? "bg-row-on" : "hover:bg-row-hover"}`}
    >
      {item === undefined && (
        <span className="col-start-2 mt-1 h-3 w-2/5 rounded-mark bg-row-hover" />
      )}
      {item === null && <span className="col-start-2 col-span-4 text-ink-2">{text.goneRow}</span>}
      {item && (
        <>
          <FileIcon name={item.name} isFolder={item.is_folder} />
          <div className="min-w-0">
            <div className="truncate font-name leading-4.5">
              <Marked name={item.name} marks={item.marks} />
            </div>
            <div className={`truncate text-path leading-4 ${isSelected ? "" : "text-ink-2"}`}>
              {place(item)}
            </div>
          </div>
          <button
            type="button"
            tabIndex={-1}
            aria-label={text.showInFolder}
            title={text.showInFolder}
            onClick={showInFolder}
            onDoubleClick={(event) => event.stopPropagation()}
            className={`grid size-7 place-items-center self-center rounded-row hover:bg-row-on ${isSelected ? "" : "invisible group-hover:visible"}`}
          >
            <FolderOpenIcon size={18} />
          </button>
          <span className={`text-second tabular-nums ${isSelected ? "" : "text-ink-2"}`}>
            {date(item.modified)}
          </span>
          <span className={`text-right text-second tabular-nums ${isSelected ? "" : "text-ink-2"}`}>
            {item.is_folder ? "" : size(item.size)}
          </span>
        </>
      )}
    </div>
  );
});

/** The folder that it is in. When Windows shows another name for it, the whole real path. */
function place({ path, name }: Item) {
  const end = `\\${name}`;
  return path.endsWith(end) ? path.slice(0, -end.length) : path;
}

function Marked({ name, marks }: Pick<Item, "name" | "marks">) {
  let end = 0;
  const parts = marks.flatMap(([from, to]) => {
    const before = name.slice(end, from);
    end = to;
    return [
      before,
      <mark key={from} className="-mx-px rounded-mark bg-mark px-px text-mark-ink">
        {name.slice(from, to)}
      </mark>,
    ];
  });
  return (
    <>
      {parts}
      {name.slice(end)}
    </>
  );
}
