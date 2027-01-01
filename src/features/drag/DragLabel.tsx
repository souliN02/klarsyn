import { ArrowRightIcon, CopyIcon } from "@phosphor-icons/react";
import { useLanguage } from "../../lib/language";
import { useNames } from "../../lib/names";
import { useView } from "../../lib/store";
import type { Drag } from "./drag";

/** Says beside the pointer what happens to the files when they are dropped now. */
export function DragLabel({ drag }: { drag: Drag }) {
  const { text, number } = useLanguage();
  const { x, y, files, landing } = useView(drag);
  const [place] = useNames(landing ? [landing.into] : []);
  if (!landing || !place) return null;
  const isCopy = landing.do === "copy";
  const Kind = isCopy ? CopyIcon : ArrowRightIcon;
  return (
    <div
      // 100% is the size of the label itself, so it never leaves the window
      style={{
        translate: `min(${x + 16}px, 100vw - 100% - 8px) min(${y + 20}px, 100vh - 100% - 8px)`,
      }}
      // Two layers make it solid enough to read. A blur would be worked out again for every move
      className="pointer-events-none fixed top-0 left-0 z-50 max-w-80 rounded-control bg-sheet"
    >
      <div className="glass flex h-8.5 items-center gap-2 rounded-control px-3">
        <Kind size={16} className="shrink-0" />
        <span className="truncate font-semibold">
          {isCopy ? text.copyTo(place.name) : text.moveTo(place.name)}
        </span>
        <span className="shrink-0 text-second tabular-nums">
          {text.items(files, number(files))}
        </span>
      </div>
    </div>
  );
}
