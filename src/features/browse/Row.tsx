import { FolderOpenIcon } from "@phosphor-icons/react";
import { type MouseEvent, memo, type ReactNode } from "react";
import { FileIcon } from "../../components/FileIcon";
import { useLanguage } from "../../lib/language";
import type { Entry } from "../../lib/rust/Entry";
import type { Where } from "../tabs/tabs";
import type { How } from "./list";

/** In a narrow pane first the size goes, and then the date. The name needs the space more. */
export const COLUMNS = {
  file: "grid grid-cols-[20px_minmax(0,1fr)_96px_72px] items-center gap-x-2.5 px-3 @max-[400px]:grid-cols-[20px_minmax(0,1fr)_96px] @max-[330px]:grid-cols-[20px_minmax(0,1fr)]",
  /** With room for a button beside the name. */
  result:
    "grid grid-cols-[20px_minmax(0,1fr)_28px_96px_72px] items-start gap-x-2.5 px-3 @max-[400px]:grid-cols-[20px_minmax(0,1fr)_28px_96px] @max-[330px]:grid-cols-[20px_minmax(0,1fr)_28px]",
};

type RowProps = {
  id: string;
  kind: keyof typeof COLUMNS;
  row: number;
  rows: number;
  top: number;
  height: number;
  /** Nothing while the row is still on its way. */
  entry: Entry | undefined;
  isSelected: boolean;
  hasCursor: boolean;
  isStill: boolean;
  /** Takes the place of the name while somebody changes it. */
  field: ReactNode;
  onSelect: (row: number, how: How) => void;
  /** The mouse goes down on this row, which can be the start of a drag. */
  onPress: (event: MouseEvent, row: number) => void;
  onOpen: (entry: Entry, where: Where) => void;
};

export const Row = memo(function Row(props: RowProps) {
  const { id, kind, row, rows, top, height, entry, isSelected, hasCursor } = props;
  const { onSelect, onPress, onOpen } = props;
  const onClick = ({ ctrlKey, shiftKey }: MouseEvent) =>
    onSelect(row, shiftKey ? "range" : ctrlKey ? "toggle" : "only");
  const padding = kind === "result" ? "pt-[7px]" : "";
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the list has the keyboard, and keys for all of this
    <div
      id={id}
      role="option"
      aria-selected={isSelected}
      aria-setsize={rows}
      aria-posinset={row + 1}
      tabIndex={-1}
      title={kind === "result" ? entry?.path : entry?.name}
      style={{ top, height }}
      data-drop={entry?.is_folder ? entry.path : undefined}
      onMouseDown={(event) => onPress(event, row)}
      onClick={onClick}
      onDoubleClick={() => entry && onOpen(entry, "here")}
      // Hidden files have a dimmed icon already, and that must not get dimmed twice
      className={`group/row ${COLUMNS[kind]} ${padding} ${entry?.is_pending ? "*:opacity-55" : ""} absolute right-0 left-2 rounded-row data-target:bg-row-on ${isSelected ? "bg-row-on" : "hover:bg-row-hover"} ${hasCursor ? "outline-ink-2/60 -outline-offset-1 group-focus-visible/list:outline-1" : ""}`}
    >
      {entry ? (
        <Cells {...props} entry={entry} />
      ) : (
        <span className="col-start-2 mt-1 h-3 w-2/5 rounded-mark bg-row-hover" />
      )}
    </div>
  );
});

function Cells(props: RowProps & { entry: Entry }) {
  const { kind, entry, isSelected, isStill, field, onOpen } = props;
  const { text, size, date } = useLanguage();
  const colour = isSelected ? "" : "text-ink-2";
  const showInFolder = (event: MouseEvent) => {
    event.stopPropagation();
    onOpen(entry, "its_folder");
  };
  return (
    <>
      <span className={entry.is_hidden ? "opacity-55" : ""}>
        <FileIcon item={entry} isStill={isStill} />
      </span>
      {kind === "file" ? (
        (field ?? <span className="truncate font-name">{entry.name}</span>)
      ) : (
        <>
          <div className="grid min-w-0">
            {field ?? (
              <div className="truncate font-name leading-4.5">
                <Marked name={entry.name} marks={entry.marks} />
              </div>
            )}
            {/* From right to left, so a long path loses its beginning. The end says more */}
            <div className={`truncate text-left text-path leading-4 [direction:rtl] ${colour}`}>
              <bdi dir="ltr">{folderOf(entry)}</bdi>
            </div>
          </div>
          <button
            type="button"
            tabIndex={-1}
            aria-label={text.showInFolder}
            title={text.showInFolder}
            onClick={showInFolder}
            onDoubleClick={(event) => event.stopPropagation()}
            className={`grid size-7 place-items-center self-center rounded-row hover:bg-row-on ${isSelected ? "" : "invisible group-hover/row:visible"}`}
          >
            <FolderOpenIcon size={18} />
          </button>
        </>
      )}
      <span className={`text-second tabular-nums @max-[330px]:hidden ${colour}`}>
        {date(entry.modified)}
      </span>
      <span className={`text-right text-second tabular-nums @max-[400px]:hidden ${colour}`}>
        {entry.is_folder ? "" : size(entry.size)}
      </span>
    </>
  );
}

/** The folder that it is in. When Windows shows another name for it, the whole real path. */
function folderOf({ path, name }: Entry) {
  const end = `\\${name}`;
  return path.endsWith(end) ? path.slice(0, -end.length) : path;
}

function Marked({ name, marks }: Pick<Entry, "name" | "marks">) {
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
