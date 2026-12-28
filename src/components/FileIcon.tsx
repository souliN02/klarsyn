import {
  FileAudioIcon,
  FileCodeIcon,
  FileCsvIcon,
  FileDocIcon,
  FileImageIcon,
  FileMdIcon,
  FileIcon as FileOfAnyKindIcon,
  FilePdfIcon,
  FilePptIcon,
  FileTxtIcon,
  FileVideoIcon,
  FileXlsIcon,
  FileZipIcon,
  FolderIcon,
  type Icon,
} from "@phosphor-icons/react";
import { useState } from "react";
import type { Item } from "../lib/rust/Item";

const KINDS: [Icon, string][] = [
  [FilePdfIcon, "pdf"],
  [FileDocIcon, "doc docx odt rtf"],
  [FileXlsIcon, "xls xlsx xlsm ods"],
  [FilePptIcon, "ppt pptx odp"],
  [FileCsvIcon, "csv"],
  [FileMdIcon, "md"],
  [FileTxtIcon, "txt log"],
  [FileZipIcon, "zip 7z rar gz tar cab"],
  [FileImageIcon, "png jpg jpeg gif webp svg bmp tif tiff heic avif psd"],
  [FileAudioIcon, "mp3 wav flac m4a ogg aac wma"],
  [FileVideoIcon, "mp4 mkv mov avi webm wmv m4v"],
  [
    FileCodeIcon,
    "js jsx ts tsx mjs cjs json html css py rs cs c h cpp hpp java go php rb sh ps1 bat cmd xml yml yaml toml sql",
  ],
];
const ICONS = new Map(KINDS.flatMap(([icon, ends]) => ends.split(" ").map((end) => [end, icon])));
/** Windows has a picture for each of these files. All others look like the rest of their type. */
const WITH_THEIR_OWN = new Set("exe lnk url ico cur ani scr msc cpl appref-ms".split(" "));

/** The pictures from Windows that were on the screen before, so they are there at once. */
const seen = new Set<string>();

type FileIconProps = {
  item: Pick<Item, "path" | "name" | "is_folder" | "modified">;
  /** Nobody is scrolling, so there is time to ask Windows for a picture. */
  isStill: boolean;
};

export function FileIcon({ item, isStill }: FileIconProps) {
  const { path, name, is_folder, modified } = item;
  if (is_folder) return <FolderIcon size={20} weight="fill" className="shrink-0 text-folder" />;
  const end = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
  const Kind = ICONS.get(end);
  if (Kind) return <Kind size={20} className="shrink-0" />;
  if (!end) return <FileOfAnyKindIcon size={20} className="shrink-0" />;
  const question = WITH_THEIR_OWN.has(end)
    ? `path=${encodeURIComponent(path)}&changed=${modified}`
    : `type=${encodeURIComponent(end)}`;
  // The key makes a new one when the row gets another file
  return <WindowsIcon key={question} question={question} isStill={isStill} />;
}

function WindowsIcon({ question, isStill }: { question: string; isStill: boolean }) {
  const [state, setState] = useState<"waiting" | "asked" | "missing">("waiting");
  if (state === "waiting" && (isStill || seen.has(question))) setState("asked");
  if (state !== "asked") return <FileOfAnyKindIcon size={20} className="shrink-0" />;
  return (
    <img
      src={`http://icon.localhost/?${question}`}
      alt=""
      draggable={false}
      onLoad={() => seen.add(question)}
      onError={() => setState("missing")}
      className="size-5 shrink-0"
    />
  );
}
