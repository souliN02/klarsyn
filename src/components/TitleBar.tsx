import { CornersInIcon, MinusIcon, SquareIcon, XIcon } from "@phosphor-icons/react";
import { type ReactNode, useEffect, useState } from "react";
import { closeWindow, minimiseWindow, toggleMaximiseWindow, watchMaximised } from "../lib/api";
import { en as text } from "../locales/en";

export function TitleBar() {
  const [maximised, setMaximised] = useState(false);
  useEffect(() => watchMaximised(setMaximised), []);

  return (
    <header data-tauri-drag-region className="flex h-11 shrink-0 justify-end text-ink">
      <WindowButton label={text.minimise} hover="hover:bg-row-on" onClick={minimiseWindow}>
        <MinusIcon />
      </WindowButton>
      <WindowButton
        label={maximised ? text.restore : text.maximise}
        hover="hover:bg-row-on"
        onClick={toggleMaximiseWindow}
      >
        {maximised ? <CornersInIcon /> : <SquareIcon />}
      </WindowButton>
      <WindowButton
        label={text.close}
        hover="hover:bg-danger hover:text-on-accent"
        onClick={closeWindow}
      >
        <XIcon />
      </WindowButton>
    </header>
  );
}

type WindowButtonProps = {
  label: string;
  hover: string;
  onClick: () => void;
  children: ReactNode;
};

function WindowButton({ label, hover, onClick, children }: WindowButtonProps) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      className={`grid w-12 place-items-center focus-visible:outline-2 focus-visible:outline-accent focus-visible:-outline-offset-2 ${hover}`}
    >
      {children}
    </button>
  );
}
