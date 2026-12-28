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

// shortcut: Windows' own icons for programs, shortcuts and other types come in phase 3
const KINDS: [Icon, string][] = [
  [FilePdfIcon, "pdf"],
  [FileDocIcon, "doc docx odt rtf"],
  [FileXlsIcon, "xls xlsx xlsm ods"],
  [FilePptIcon, "ppt pptx odp"],
  [FileCsvIcon, "csv"],
  [FileMdIcon, "md"],
  [FileTxtIcon, "txt log"],
  [FileZipIcon, "zip 7z rar gz tar cab"],
  [FileImageIcon, "png jpg jpeg gif webp svg bmp ico tif tiff heic avif psd"],
  [FileAudioIcon, "mp3 wav flac m4a ogg aac wma"],
  [FileVideoIcon, "mp4 mkv mov avi webm wmv m4v"],
  [
    FileCodeIcon,
    "js jsx ts tsx mjs cjs json html css py rs cs c h cpp hpp java go php rb sh ps1 bat cmd xml yml yaml toml sql",
  ],
];
const ICONS = new Map(KINDS.flatMap(([icon, ends]) => ends.split(" ").map((end) => [end, icon])));

export function FileIcon({ name, isFolder }: { name: string; isFolder: boolean }) {
  if (isFolder) return <FolderIcon size={20} weight="fill" className="text-folder" />;
  const Kind = ICONS.get(name.slice(name.lastIndexOf(".") + 1).toLowerCase());
  return Kind ? <Kind size={20} /> : <FileOfAnyKindIcon size={20} />;
}
