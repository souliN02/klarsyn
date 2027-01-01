import { MagnifyingGlassIcon, QuestionIcon, XIcon } from "@phosphor-icons/react";
import { type KeyboardEvent, type Ref, useImperativeHandle, useRef } from "react";
import { useLanguage } from "../../lib/language";
import { areFiles } from "../browse/keys";
import { Help } from "./Help";

/** The service refuses anything longer. */
const LONGEST = 512;

type SearchFieldProps = {
  /** Puts the cursor in the field and selects what is in it. */
  focus: Ref<() => void>;
  typed: string;
  /** The list with the results and the row that is selected in it, for programs that read aloud. */
  list: string;
  selectedRow: string | undefined;
  everywhere: boolean;
  /** Nothing while the service doesn't run, because then only the folder can be searched. */
  onEverywhere: ((everywhere: boolean) => void) | undefined;
  onType: (typed: string, time: number) => void;
  onKeyDown: (event: KeyboardEvent) => void;
  /** Somebody pastes files, which can't be searched for. */
  onPasteFiles: () => void;
};

export function SearchField(props: SearchFieldProps) {
  const { focus, typed, list, selectedRow, everywhere, onEverywhere, onType, onKeyDown } = props;
  const { onPasteFiles } = props;
  const { text } = useLanguage();
  const field = useRef<HTMLInputElement>(null);
  /** The last key is held down, which would paste the same files again and again. */
  const isHeld = useRef(false);
  useImperativeHandle(focus, () => () => field.current?.select());

  return (
    <search className="glass mr-6 flex h-9 max-w-110 shrink-0 grow-[1000] basis-60 items-center rounded-control pr-1.5 pl-3 has-[input:focus]:border-ink-2/50">
      <MagnifyingGlassIcon size={18} className="pointer-events-none shrink-0" aria-hidden />
      <input
        ref={field}
        // biome-ignore lint/a11y/noAutofocus: most of the time somebody opens the window to find a file
        autoFocus
        role="combobox"
        aria-label={text.search}
        aria-expanded={selectedRow !== undefined}
        aria-controls={list}
        aria-activedescendant={selectedRow}
        aria-autocomplete="list"
        placeholder={text.search}
        value={typed}
        maxLength={LONGEST}
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => onType(event.target.value, event.nativeEvent.timeStamp)}
        onKeyDown={(event) => {
          isHeld.current = event.repeat;
          onKeyDown(event);
        }}
        onPaste={(event) => {
          if (!areFiles(event.clipboardData.types)) return;
          event.preventDefault();
          if (!isHeld.current) onPasteFiles();
        }}
        className="h-full min-w-0 flex-1 truncate bg-transparent px-2.5 outline-none select-text placeholder:text-ink"
      />
      {typed ? (
        <button
          type="button"
          aria-label={text.clear}
          title={text.clear}
          onClick={(event) => {
            onType("", event.timeStamp);
            field.current?.focus();
          }}
          className="grid size-6 shrink-0 place-items-center rounded-row hover:bg-row-hover"
        >
          <XIcon size={14} />
        </button>
      ) : (
        <button
          type="button"
          aria-label={text.howToSearch}
          title={text.howToSearch}
          popoverTarget="how-to-search"
          className="grid size-6 shrink-0 place-items-center rounded-row hover:bg-row-hover"
        >
          <QuestionIcon size={16} />
        </button>
      )}
      <button
        type="button"
        title={everywhere ? text.searchHere : text.searchEverywhere}
        disabled={!onEverywhere}
        onClick={() => {
          onEverywhere?.(!everywhere);
          field.current?.focus();
        }}
        className="ml-1.5 shrink-0 rounded-row bg-row-on px-2.5 py-0.5 font-medium text-second"
      >
        {everywhere && onEverywhere ? text.everywhere : text.thisFolder}
      </button>
      <div
        id="how-to-search"
        popover="auto"
        className="glass glass-over-content inset-auto m-0 mt-3 rounded-control p-2 text-ink opacity-0 transition-opacity duration-150 [position-area:bottom_span-left] open:opacity-100 motion-reduce:transition-none starting:open:opacity-0"
      >
        <Help />
      </div>
    </search>
  );
}
