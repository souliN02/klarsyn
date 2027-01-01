import {
  AppWindowIcon,
  ArrowSquareOutIcon,
  CaretDownIcon,
  CaretUpIcon,
  CheckIcon,
  ClipboardIcon,
  CodeIcon,
  CopyIcon,
  FilePlusIcon,
  FolderOpenIcon,
  FolderPlusIcon,
  type Icon,
  InfoIcon,
  LinkIcon,
  PencilSimpleIcon,
  ScissorsIcon,
  SquareSplitHorizontalIcon,
  TabsIcon,
  TerminalWindowIcon,
  TrashIcon,
} from "@phosphor-icons/react";
import {
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { canPaste } from "../../lib/api";
import { useLanguage } from "../../lib/language";
import type { Text } from "../../locales/en";
import type { ListView } from "../browse/list";
import type { Choice, Sortable } from "./menu";

/** How far the menu stays from the edges of the window. */
const MARGIN = 8;

const ICONS: Record<keyof Text["commands"], Icon> = {
  open: ArrowSquareOutIcon,
  open_with: AppWindowIcon,
  open_in_tab: TabsIcon,
  open_beside: SquareSplitHorizontalIcon,
  show_in_folder: FolderOpenIcon,
  cut: ScissorsIcon,
  copy: CopyIcon,
  copy_path: LinkIcon,
  paste: ClipboardIcon,
  rename: PencilSimpleIcon,
  recycle: TrashIcon,
  new_folder: FolderPlusIcon,
  new_file: FilePlusIcon,
  terminal: TerminalWindowIcon,
  code: CodeIcon,
  properties: InfoIcon,
};

/** Where somebody has asked for a menu, and what is in it. */
export type Opening = {
  x: number;
  y: number;
  /** With the keyboard, the first line is chosen from the start. */
  isByKey: boolean;
  choices: Choice[][];
  view: ListView;
};

type ContextMenuProps = Opening & {
  onDo: (command: keyof Text["commands"]) => void;
  onSort: (column: Sortable) => void;
  onClose: () => void;
};

/** Beside the mouse, or on the other side of it when there is no room. */
const fit = (at: number, size: number, room: number) =>
  at + size + MARGIN <= room ? at : Math.max(MARGIN, at - size);

/** What can be done with the files or the folder under the mouse. */
export function ContextMenu(props: ContextMenuProps) {
  const { x, y, isByKey, choices, view, onDo, onSort, onClose } = props;
  const { text } = useLanguage();
  const box = useRef<HTMLDivElement>(null);
  const hasFiles = useFilesToPaste();

  useLayoutEffect(() => {
    const menu = box.current;
    if (!menu) return;
    menu.showPopover();
    const { width, height } = menu.getBoundingClientRect();
    menu.style.left = `${fit(x, width, window.innerWidth)}px`;
    menu.style.top = `${fit(y, height, window.innerHeight)}px`;
    const first = menu.querySelector("button");
    (isByKey && first ? first : menu).focus();
  }, [x, y, isByKey]);

  // As everywhere else in Windows
  useEffect(() => {
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);

  return (
    <div
      ref={box}
      role="menu"
      aria-label={text.menu}
      tabIndex={-1}
      popover="auto"
      onToggle={(event) => event.newState === "closed" && onClose()}
      onKeyDown={onKeyDown}
      className="glass glass-over-content fixed inset-auto m-0 max-h-[calc(100dvh-16px)] w-max min-w-60 overflow-y-auto rounded-control p-1.5 text-ink outline-none"
    >
      {choices.map((group, at) => (
        <div
          key={at}
          className="not-first:mt-1.5 not-first:border-edge not-first:border-t not-first:pt-1.5"
        >
          {group.some((choice) => "sortsBy" in choice) && (
            <div className="px-2.5 pt-0.5 pb-1 font-semibold text-second">{text.sortedBy}</div>
          )}
          {group.map((choice) => {
            if ("sortsBy" in choice) {
              const { sortsBy } = choice;
              const isOn = view.sorting.by === sortsBy;
              const Direction = view.sorting.descending ? CaretDownIcon : CaretUpIcon;
              return (
                <Line
                  key={sortsBy}
                  name={text[sortsBy]}
                  isOn={isOn}
                  isOff={view.found?.is_cut}
                  onChoose={() => onSort(sortsBy)}
                  end={isOn && <Direction size={12} />}
                >
                  {isOn && <CheckIcon size={16} />}
                </Line>
              );
            }
            const { does, hasNoKey } = choice;
            const [name, keys] = text.commands[does];
            const Kind = ICONS[does];
            return (
              <Line
                key={does}
                name={name}
                isOff={does === "paste" && !hasFiles}
                onChoose={() => onDo(does)}
                end={hasNoKey ? "" : keys}
              >
                <Kind size={18} />
              </Line>
            );
          })}
        </div>
      ))}
    </div>
  );
}

type LineProps = {
  name: string;
  /** Only for a column: whether the list is sorted by it. */
  isOn?: boolean;
  isOff?: boolean | undefined;
  onChoose: () => void;
  /** The key that does the same. */
  end: ReactNode;
  children: ReactNode;
};

function Line({ name, isOn, isOff, onChoose, end, children }: LineProps) {
  return (
    // biome-ignore lint/a11y/useAriaPropsSupportedByRole: a line for a column has the role that needs it
    <button
      type="button"
      role={isOn === undefined ? "menuitem" : "menuitemradio"}
      aria-checked={isOn}
      disabled={isOff}
      tabIndex={-1}
      onClick={onChoose}
      // The mouse and the keys choose the same line, so there is never more than one
      onPointerMove={(event) => event.currentTarget.focus()}
      onPointerLeave={(event) => event.currentTarget.closest<HTMLElement>("[role=menu]")?.focus()}
      className="flex h-8 w-full items-center gap-2.5 rounded-row px-2.5 text-left outline-none focus:bg-row-on disabled:opacity-45"
    >
      <span className="grid size-4.5 shrink-0 place-items-center">{children}</span>
      <span className="flex-1">{name}</span>
      <span className="pl-5 text-second">{end}</span>
    </button>
  );
}

/** Greyed out until Windows has said that there is something, which nobody has time to see. */
function useFilesToPaste() {
  const [hasFiles, setHasFiles] = useState(false);
  useEffect(() => {
    canPaste().then(setHasFiles);
  }, []);
  return hasFiles;
}

function onKeyDown(event: KeyboardEvent<HTMLElement>) {
  // Nothing behind the menu may hear the keys
  event.stopPropagation();
  const { key, ctrlKey, altKey, currentTarget } = event;
  const lines = [...currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled")];
  const at = lines.indexOf(document.activeElement as HTMLButtonElement);
  const places: Partial<Record<string, number>> = {
    ArrowDown: at + 1,
    ArrowUp: at < 0 ? -1 : at - 1,
    Home: 0,
    End: -1,
  };
  const startsWith = (line: HTMLButtonElement) =>
    line.textContent?.toLowerCase().startsWith(key.toLowerCase());
  const following = [...lines.slice(at + 1), ...lines.slice(0, at + 1)];
  const next = Object.hasOwn(places, key)
    ? (lines.at(places[key] ?? 0) ?? lines[0])
    : key.length === 1 && key !== " " && ctrlKey === altKey
      ? following.find(startsWith)
      : undefined;
  next?.focus();
  // Enter and the space bar press the line, and Escape closes the menu
  if (!["Enter", " ", "Escape"].includes(key)) event.preventDefault();
}
