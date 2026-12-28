import { CornersInIcon, MinusIcon, SquareIcon, XIcon } from "@phosphor-icons/react";
import { type ReactNode, useEffect, useState } from "react";
import { closeWindow, minimiseWindow, toggleMaximiseWindow, watchMaximised } from "../lib/api";
import { useLanguage } from "../lib/language";

/** The top of the window: whatever is put in it, and Windows' three buttons. */
export function TitleBar({ children }: { children: ReactNode }) {
  const { text } = useLanguage();
  const [maximised, setMaximised] = useState(false);
  useEffect(() => watchMaximised(setMaximised), []);

  return (
    <header data-tauri-drag-region className="flex h-15 shrink-0 items-center pl-3">
      {children}
      <BarButton label={text.minimise} onClick={minimiseWindow}>
        <MinusIcon size={16} />
      </BarButton>
      <BarButton label={maximised ? text.restore : text.maximise} onClick={toggleMaximiseWindow}>
        {maximised ? <CornersInIcon size={16} /> : <SquareIcon size={16} />}
      </BarButton>
      <BarButton label={text.close} onClick={closeWindow} isDanger>
        <XIcon size={16} />
      </BarButton>
    </header>
  );
}

type BarButtonProps = {
  label: string;
  onClick?: () => void;
  isDanger?: boolean;
  /** The menu that the button opens. */
  popoverTarget?: string;
  children: ReactNode;
};

/** The button itself reaches the edge of the window, so it can be hit without aiming. */
export function BarButton({ label, onClick, isDanger, popoverTarget, children }: BarButtonProps) {
  const colours = isDanger
    ? "group-hover:bg-danger group-hover:text-on-accent"
    : "group-hover:bg-row-hover group-active:bg-row-on";
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      popoverTarget={popoverTarget}
      className="group grid h-full w-10 shrink-0 place-items-center outline-none last:w-12 last:pr-2"
    >
      <span
        className={`grid size-9 place-items-center rounded-header group-focus-visible:outline-2 group-focus-visible:outline-accent ${colours}`}
      >
        {children}
      </span>
    </button>
  );
}
