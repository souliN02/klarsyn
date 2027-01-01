import { type FocusEvent, type KeyboardEvent, useEffect, useLayoutEffect, useRef } from "react";
import { useLanguage } from "../../lib/language";
import type { List, Naming } from "./list";

type NameFieldProps = {
  list: List;
  naming: Naming;
  isFolder: boolean;
  /** After a click somewhere else it says when that was, and what was typed until then. */
  onSave: (list: List, since?: number, naming?: Naming) => void;
  onGiveUp: () => void;
};

/** Takes the place of a name while somebody changes it. */
export function NameField({ list, naming, isFolder, onSave, onGiveUp }: NameFieldProps) {
  const { text } = useLanguage();
  const field = useRef<HTMLInputElement>(null);
  const { typed, state } = naming;
  const isRefused = state === "refused";

  // The part that people change. What comes after the last dot says which program opens the file
  useLayoutEffect(() => {
    const dot = isFolder ? 0 : typed.lastIndexOf(".");
    field.current?.focus({ preventScroll: true });
    field.current?.setSelectionRange(0, dot > 0 ? dot : typed.length);
  }, []);

  const isPressed = useRef(false);
  useEffect(() => {
    const press = ({ type }: PointerEvent) => {
      isPressed.current = type === "pointerdown";
    };
    window.addEventListener("pointerdown", press, true);
    window.addEventListener("pointerup", press, true);
    return () => {
      window.removeEventListener("pointerdown", press, true);
      window.removeEventListener("pointerup", press, true);
    };
  }, []);

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Enter") onSave(list);
    else if (event.key === "Escape") onGiveUp();
  };
  const onBlur = ({ currentTarget, relatedTarget }: FocusEvent<HTMLInputElement>) => {
    // Another window or a question has the keys for a moment, and nobody has finished typing
    if (currentTarget === document.activeElement || relatedTarget?.closest("dialog")) return;
    // Whoever leaves a name that was refused doesn't want it any more
    if (isRefused) {
      onGiveUp();
      return;
    }
    const since = performance.now();
    const save = () => onSave(list, since, naming);
    // A click isn't over before the button is up, and it would miss if the rows moved until then
    if (isPressed.current)
      window.addEventListener("pointerup", () => setTimeout(save), { once: true });
    else save();
  };
  return (
    <input
      ref={field}
      aria-label={text.newName}
      aria-invalid={isRefused}
      value={typed}
      autoComplete="off"
      spellCheck={false}
      onChange={(event) => list.changeNaming({ typed: event.target.value, state: "typing" })}
      onKeyDown={onKeyDown}
      onBlur={onBlur}
      // These clicks are for the text, and not for the row
      onClick={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      className={`-mx-1.5 min-w-0 rounded-mark bg-sheet px-1.5 font-name leading-5.5 outline-1 outline-offset-0 select-text selection:bg-accent/45 focus-visible:outline-1 focus-visible:outline-offset-0 ${isRefused ? "outline-danger" : "outline-ink-2"}`}
    />
  );
}
