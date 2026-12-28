import { MagnifyingGlassIcon, XIcon } from "@phosphor-icons/react";
import { type KeyboardEvent, type Ref, useImperativeHandle, useRef } from "react";
import { useLanguage } from "../../lib/language";

/** The service refuses anything longer. */
const LONGEST = 512;

type SearchFieldProps = {
  /** Puts the cursor in the field and selects what is in it. */
  focus: Ref<() => void>;
  typed: string;
  /** The row that the arrow keys have reached, for programs that read the screen aloud. */
  selectedRow: string | undefined;
  onType: (typed: string, time: number) => void;
  onKeyDown: (event: KeyboardEvent) => void;
};

export function SearchField({ focus, typed, selectedRow, onType, onKeyDown }: SearchFieldProps) {
  const { text } = useLanguage();
  const field = useRef<HTMLInputElement>(null);
  useImperativeHandle(focus, () => () => field.current?.select());

  return (
    <search className="glass relative mr-6 flex h-9 max-w-160 min-w-0 flex-1 items-center rounded-control has-[input:focus]:border-ink-2/50">
      <MagnifyingGlassIcon size={18} className="pointer-events-none absolute left-3" aria-hidden />
      <input
        ref={field}
        // biome-ignore lint/a11y/noAutofocus: searching is all that this window is for
        autoFocus
        role="combobox"
        aria-label={text.search}
        aria-expanded={selectedRow !== undefined}
        aria-controls="results"
        aria-activedescendant={selectedRow}
        aria-autocomplete="list"
        placeholder={text.search}
        value={typed}
        maxLength={LONGEST}
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => onType(event.target.value, event.nativeEvent.timeStamp)}
        onKeyDown={onKeyDown}
        className="size-full rounded-control bg-transparent pr-10 pl-10 outline-none select-text placeholder:text-ink"
      />
      {typed && (
        <button
          type="button"
          aria-label={text.clear}
          title={text.clear}
          onClick={(event) => {
            onType("", event.timeStamp);
            field.current?.focus();
          }}
          className="absolute right-1.5 grid size-6 place-items-center rounded-row hover:bg-row-hover"
        >
          <XIcon size={14} />
        </button>
      )}
    </search>
  );
}
