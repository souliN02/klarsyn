import {
  CaretLeftIcon,
  CaretRightIcon,
  PushPinIcon,
  SlidersHorizontalIcon,
} from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { useLanguage } from "../../lib/language";
import { useNames } from "../../lib/names";
import { isSame, wayTo } from "../../lib/paths";
import type { Settings } from "../../lib/rust/Settings";

/** With more folders than this in the path, the ones in the middle are left out. */
const MOST = 4;

type PaneHeaderProps = {
  folder: string;
  /** What the pane shows instead of the folder, such as the results of a search. */
  title: string | null;
  settings: Settings;
  /** Somebody is typing an address. */
  isTyping: boolean;
  onTyping: (isTyping: boolean) => void;
  onBack: (() => void) | undefined;
  onForward: (() => void) | undefined;
  onOpen: (folder: string) => void;
  onGo: (typed: string) => void;
  onChange: (change: Partial<Settings>) => void;
};

/** Floats over the rows: where this is, and the way to other places. */
export function PaneHeader(props: PaneHeaderProps) {
  const { folder, title, settings, isTyping, onTyping, onBack, onForward, onGo, onChange } = props;
  const { text } = useLanguage();
  const { pinned } = settings;
  const isPinned = pinned.some((path) => isSame(path, folder));
  const pin = () => {
    const others = pinned.filter((path) => !isSame(path, folder));
    onChange({ pinned: isPinned ? others : [...others, folder] });
  };
  return (
    <header className="glass glass-over-content absolute inset-x-2 top-2 z-10 flex h-9.5 items-center rounded-header px-1">
      <HeaderButton label={text.back} onClick={onBack}>
        <CaretLeftIcon size={16} />
      </HeaderButton>
      <HeaderButton label={text.forward} onClick={onForward}>
        <CaretRightIcon size={16} />
      </HeaderButton>
      {isTyping ? (
        <AddressField folder={folder} onGo={onGo} onClose={() => onTyping(false)} />
      ) : title === null ? (
        <Path {...props} />
      ) : (
        <h1 className="min-w-0 flex-1 truncate px-2 font-semibold">{title}</h1>
      )}
      {title === null && (
        <>
          <HeaderButton label={isPinned ? text.unpin : text.pin} isOn={isPinned} onClick={pin}>
            <PushPinIcon size={18} weight={isPinned ? "fill" : "regular"} />
          </HeaderButton>
          <HeaderButton label={text.view} popoverTarget="view">
            <SlidersHorizontalIcon size={18} />
          </HeaderButton>
          <div
            id="view"
            popover="auto"
            className="glass glass-over-content inset-auto m-0 mt-2 w-52 rounded-control p-2 text-ink opacity-0 transition-opacity duration-150 [position-area:bottom_span-left] open:opacity-100 motion-reduce:transition-none starting:open:opacity-0"
          >
            <Choice
              label={text.foldersFirst}
              isOn={settings.folders_first}
              onChange={(folders_first) => onChange({ folders_first })}
            />
            <Choice
              label={text.hiddenFiles}
              isOn={settings.hidden_files}
              onChange={(hidden_files) => onChange({ hidden_files })}
            />
          </div>
        </>
      )}
    </header>
  );
}

type HeaderButtonProps = {
  label: string;
  /** Nothing for a button that can't be used right now. */
  onClick?: (() => void) | undefined;
  popoverTarget?: string;
  isOn?: boolean;
  children: ReactNode;
};

function HeaderButton({ label, onClick, popoverTarget, isOn, children }: HeaderButtonProps) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={isOn}
      disabled={!onClick && !popoverTarget}
      onClick={onClick}
      popoverTarget={popoverTarget}
      className="grid size-7.5 shrink-0 place-items-center rounded-row hover:bg-row-hover active:bg-row-on disabled:bg-transparent disabled:opacity-35"
    >
      {children}
    </button>
  );
}

type ChoiceProps = { label: string; isOn: boolean; onChange: (isOn: boolean) => void };

function Choice({ label, isOn, onChange }: ChoiceProps) {
  return (
    <label className="flex h-8.5 items-center gap-2.5 rounded-row px-2 hover:bg-row-hover">
      <input type="checkbox" checked={isOn} onChange={(event) => onChange(event.target.checked)} />
      {label}
    </label>
  );
}

/** The folders on the way, from the last pinned one on. What comes before it says nothing new. */
function Path({ folder, settings, onOpen, onTyping }: PaneHeaderProps) {
  const { text } = useLanguage();
  const way = useNames(wayTo(folder));
  const isPinned = ({ path }: { path: string }) => settings.pinned.some((pin) => isSame(pin, path));
  const shown = way.slice(Math.max(0, way.findLastIndex(isPinned)));
  const isLong = shown.length > MOST;
  const places = isLong ? [...shown.slice(0, 1), ...shown.slice(1 - MOST)] : shown;
  return (
    <>
      <ol aria-label={text.address} className="flex min-w-0 items-center">
        {places.map(({ path, name }, at) => (
          <li key={path} className="flex min-w-0 items-center">
            {at > 0 && <CaretRightIcon size={12} className="mx-0.5 shrink-0" />}
            {at === 1 && isLong && (
              <>
                <button
                  type="button"
                  title={folder}
                  aria-label={text.typeAddress}
                  onClick={() => onTyping(true)}
                  className="h-7.5 rounded-row px-1.5 hover:bg-row-hover"
                >
                  …
                </button>
                <CaretRightIcon size={12} className="mx-0.5 shrink-0" />
              </>
            )}
            <button
              type="button"
              title={path}
              aria-current={at === places.length - 1 ? "page" : undefined}
              onClick={() => onOpen(path)}
              className="h-7.5 truncate rounded-row px-1.5 font-semibold hover:bg-row-hover"
            >
              {name}
            </button>
          </li>
        ))}
      </ol>
      <button
        type="button"
        aria-label={text.typeAddress}
        title={text.typeAddress}
        onClick={() => onTyping(true)}
        className="h-full min-w-6 flex-1 cursor-text"
      />
    </>
  );
}

type AddressFieldProps = { folder: string; onGo: (typed: string) => void; onClose: () => void };

function AddressField({ folder, onGo, onClose }: AddressFieldProps) {
  const { text } = useLanguage();
  return (
    <input
      // biome-ignore lint/a11y/noAutofocus: somebody has just asked for this field
      autoFocus
      aria-label={text.address}
      defaultValue={folder}
      autoComplete="off"
      spellCheck={false}
      onFocus={(event) => event.target.select()}
      onBlur={onClose}
      onKeyDown={(event) => {
        if (event.key === "Enter") onGo(event.currentTarget.value);
        else if (event.key === "Escape") onClose();
      }}
      className="h-7.5 min-w-0 flex-1 rounded-row bg-transparent px-2 select-text"
    />
  );
}
