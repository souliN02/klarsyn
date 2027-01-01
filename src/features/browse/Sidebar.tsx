import {
  DesktopIcon,
  DownloadSimpleIcon,
  FileTextIcon,
  FilmStripIcon,
  FolderIcon,
  HardDriveIcon,
  type Icon,
  ImageIcon,
  MusicNotesIcon,
  UsbIcon,
} from "@phosphor-icons/react";
import { type ReactNode, useEffect, useState } from "react";
import * as api from "../../lib/api";
import { useLanguage } from "../../lib/language";
import { useNames } from "../../lib/names";
import { isSame, nameOf } from "../../lib/paths";
import type { Drive } from "../../lib/rust/Drive";

/** How often the window looks for drives that were plugged in or pulled out. */
const LOOK = 2000;

/** By their name on the disk, which is English in every language of Windows. */
const ICONS: Record<string, Icon> = {
  Desktop: DesktopIcon,
  Documents: FileTextIcon,
  Downloads: DownloadSimpleIcon,
  Music: MusicNotesIcon,
  Pictures: ImageIcon,
  Videos: FilmStripIcon,
};

type SidebarProps = {
  pinned: string[];
  /** The folder on the screen, or nothing while there are results. */
  current: string | null;
  onOpen: (folder: string) => void;
};

export function Sidebar({ pinned, current, onOpen }: SidebarProps) {
  const { text, size } = useLanguage();
  const places = useNames(pinned);
  const drives = useDrives();
  const isCurrent = (path: string) => current !== null && isSame(path, current);
  return (
    <nav className="glass flex w-55 shrink-0 flex-col gap-4 overflow-y-auto rounded-pane p-2">
      {places.length > 0 && (
        <Group title={text.pinned}>
          {places.map(({ path, name }) => {
            const Kind = ICONS[nameOf(path)] ?? FolderIcon;
            return (
              <Entry key={path} path={path} isCurrent={isCurrent(path)} onOpen={onOpen}>
                <Kind size={20} className="shrink-0" />
                <span className="truncate">{name}</span>
              </Entry>
            );
          })}
        </Group>
      )}
      <Group title={text.drives}>
        {drives.map(({ path, name, is_removable, used, total }) => (
          <Entry
            key={path}
            path={path}
            title={text.used(size(used), size(total))}
            isCurrent={isCurrent(path)}
            onOpen={onOpen}
          >
            {is_removable ? (
              <UsbIcon size={20} className="shrink-0" />
            ) : (
              <HardDriveIcon size={20} className="shrink-0" />
            )}
            <span className="flex-1 truncate">{name}</span>
            <span className="text-second">{nameOf(path)}</span>
            <span className="absolute inset-x-3 bottom-1.5 h-1 overflow-hidden rounded-mark bg-ink-2/25">
              <span
                className="block h-full rounded-mark bg-ink-2"
                style={{ width: `${(used / total) * 100}%` }}
              />
            </span>
          </Entry>
        ))}
      </Group>
    </nav>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section>
      <h2 className="px-3 pt-1.5 pb-1 font-semibold text-second">{title}</h2>
      {children}
    </section>
  );
}

type EntryProps = {
  path: string;
  title?: string;
  isCurrent: boolean;
  onOpen: (folder: string) => void;
  children: ReactNode;
};

function Entry({ path, title, isCurrent, onOpen, children }: EntryProps) {
  return (
    <button
      type="button"
      title={title ?? path}
      data-drop={path}
      aria-current={isCurrent ? "page" : undefined}
      onClick={() => onOpen(path)}
      className={`relative flex w-full items-center gap-2.5 rounded-row px-3 text-left data-target:bg-row-on ${title ? "h-11 pb-2.5" : "h-8.5"} ${isCurrent ? "bg-row-on" : "hover:bg-row-hover"}`}
    >
      {children}
    </button>
  );
}

function useDrives() {
  const [drives, setDrives] = useState<Drive[]>([]);
  useEffect(() => {
    const look = () => {
      if (document.visibilityState === "visible") api.drives().then(setDrives);
    };
    look();
    const timer = setInterval(look, LOOK);
    return () => clearInterval(timer);
  }, []);
  return drives;
}
