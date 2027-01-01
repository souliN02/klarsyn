import type { Command } from "../features/actions/commands";
import type { ForGood } from "../lib/rust/ForGood";
import type { Kind } from "../lib/rust/Kind";
import type { Reason } from "../lib/rust/Reason";

export const en = {
  minimise: "Minimise",
  maximise: "Maximise",
  restore: "Restore",
  close: "Close",
  tabs: "Tabs",
  newTab: "New tab (Ctrl+T)",
  closeTab: "Close tab (Ctrl+W)",
  switchPane: "Show the other pane (F6)",
  settings: "Settings",
  language: "Language",

  back: "Back (Alt+Left)",
  forward: "Forward (Alt+Right)",
  address: "Address",
  typeAddress: "Type an address (Ctrl+L)",
  noAddress: (typed: string) => `There is no file or folder called "${typed}".`,
  pin: "Pin to the sidebar",
  unpin: "Remove from the sidebar",
  pinned: "Pinned",
  drives: "Drives",
  used: (used: string, total: string) => `${used} of ${total} used`,
  view: "View",
  foldersFirst: "Folders first",
  hiddenFiles: "Hidden files",

  name: "Name",
  modified: "Modified",
  size: "Size",
  sortBy: (column: string) => `Sort by ${column.toLowerCase()}`,
  sortedBy: "Sort by",
  filesIn: "Files in this folder",
  items: (count: number, shown: string) => (count === 1 ? "1 item" : `${shown} items`),
  leftOut: (_count: number, shown: string) => `${shown} hidden`,
  selected: (shown: string) => `${shown} selected`,
  readingFolder: "Reading the folder",
  emptyFolder: "This folder is empty.",
  onlyHidden: "There are only hidden files in this folder.",
  closedFolder: "Windows won't let you open this folder.",
  goneFolder: "This folder isn't there any more. It was moved, renamed or deleted.",
  refusedFolder: (reason: string) => `Windows couldn't open this folder: ${reason}`,
  moreInFolder: (shown: string) =>
    `Only the first ${shown} are shown. Search in this folder to find the rest.`,

  moveTo: (folder: string) => `Move to ${folder}`,
  copyTo: (folder: string) => `Copy to ${folder}`,

  search: "Search for files and folders",
  clear: "Clear",
  howToSearch: "How to search",
  everywhere: "Everywhere",
  thisFolder: "This folder",
  searchEverywhere: "Search everywhere (Ctrl+F)",
  searchHere: "Only search this folder (Ctrl+Shift+F)",
  resultsFor: (query: string) => `Results for ${query}`,
  resultsIn: (query: string, folder: string) => `Results for ${query} in ${folder}`,
  names: "Names",
  systemFolders: "System and app folders",
  files: (count: number, shown: string) => (count === 1 ? "1 file" : `${shown} files`),
  showInFolder: "Show in folder (Ctrl+Enter)",
  nothingFound: (query: string) => `No file or folder has "${query}" in its name.`,
  nothingFoundIn: (query: string, folder: string) =>
    `No file or folder in ${folder} has "${query}" in its name.`,
  moreThanShown: (shown: string) =>
    `Only the first ${shown} are shown. Type more to find the rest.`,
  bestOf: (shown: string, total: string) =>
    `The best ${shown} of ${total} are shown. Type more to sort them.`,
  tooManyToSort: "There are too many results to sort. Type more.",

  start: "Type part of a name",
  examples: [
    ["budget 2026", "Both words, in any order"],
    ["ext:pdf,docx", "Only these types of file"],
    ["kind:folder", "Only folders"],
    ["in:School", "Only in folders called School"],
    ["not:old", 'Nothing with "old" in its name'],
  ] as [typed: string, finds: string][],

  upToDate: (names: string) => `${names} names, up to date`,
  building: (percent: number) =>
    `Reading the drive, ${percent}% done. Some files may be missing from the results until then.`,
  catchingUp: (changes: string) => `Catching up on ${changes} changes`,
  failed: (drive: string) => `${drive} can't be read, so its files are missing from the results.`,
  connecting: "Connecting to the search service",
  notRunning: "The search service isn't running, so only this folder is searched.",
  walking: (names: string) =>
    `Reading this folder, ${names} names so far. Some files may still be missing from the results.`,
  walked: (names: string) => `${names} names in this folder`,
  closedFolders: (count: number, shown: string) =>
    count === 1
      ? "1 folder can't be opened, so its files are missing from the results."
      : `${shown} folders can't be opened, so their files are missing from the results.`,
  startService: "Start it (asks for admin)",
  otherVersion: "The search service is from another version of Klarsyn, so it must start again.",
  restartService: "Start it again (asks for admin)",
  notStarted: "The search service couldn't be started. Installing Klarsyn again usually helps.",

  commands: {
    open: ["Open", "Enter"],
    open_with: ["Open with", ""],
    open_in_tab: ["Open in new tab", "Ctrl+Enter"],
    open_beside: ["Open in other pane", "Shift+Enter"],
    show_in_folder: ["Show in folder", "Ctrl+Enter"],
    cut: ["Cut", "Ctrl+X"],
    copy: ["Copy", "Ctrl+C"],
    copy_path: ["Copy path", "Ctrl+Shift+C"],
    paste: ["Paste", "Ctrl+V"],
    rename: ["Rename", "F2"],
    recycle: ["Delete", "Del"],
    new_folder: ["New folder", "Ctrl+Shift+N"],
    new_file: ["New text file", ""],
    terminal: ["Open in Terminal", ""],
    code: ["Open in VS Code", ""],
    properties: ["Properties", "Alt+Enter"],
  } satisfies Partial<Record<Command, [name: string, keys: string]>>,
  menu: "What to do with the files",
  newFolder: "New folder (Ctrl+Shift+N)",
  nameOfFolder: "New folder",
  nameOfFile: "New text file.txt",
  newName: "New name",
  noFolder: "These are search results, and not a folder. Open a folder first.",
  nothingToPaste: "There are no files to paste. Copy or cut some first.",
  clipboardBusy: "Another program is using the clipboard. Try again.",
  needsTwoPanes: "This needs a second pane. Open it with Ctrl+2.",
  otherHasNoFolder: "The other pane shows search results. Open a folder there first.",
  oneAtATime: "This works with one item at a time. Select only one.",
  tooManyToOpen: (most: number) => `Klarsyn opens at most ${most} items at a time. Select fewer.`,

  cancel: "Cancel",
  sameName: (name: string) => `"${name}" is already in this folder.`,
  newOne: "New",
  oldOne: "Already there",
  newer: "Newer",
  larger: "Larger",
  cannotReplace: "One of them is a folder, so it can't be replaced.",
  replace: "Replace",
  keepBoth: "Keep both",
  skip: "Skip",
  forAll: (count: number, shown: string) =>
    count === 1 ? "Do the same for the other one" : `Do the same for the other ${shown}`,
  deleteForGood: (items: string) => `Delete ${items} permanently?`,
  noWayBack: (count: number, size: string) =>
    count === 1
      ? `It takes up ${size} and can't be brought back.`
      : `They take up ${size} and can't be brought back.`,
  whyForGood: {
    wanted: "",
    too_large: "There isn't room for that much in the Recycle Bin.",
    bad_path: "The Recycle Bin can't keep such a name, or such a long path.",
    unread: "Windows won't show everything in it, so nobody knows if it fits in the Recycle Bin.",
    no_bin: "This drive has no Recycle Bin.",
  } satisfies Record<ForGood, string>,
  deletePermanently: "Delete permanently",
  deleteSystem: "Delete from system and app folders?",
  deletesSystem: (count: number, shown: string) =>
    count === 1
      ? "1 item is in a system or app folder. Windows or a program may stop working without it."
      : `${shown} items are in system and app folders. Windows or some programs may stop working without them.`,
  deleteAnyway: "Delete anyway",

  preparing: "Getting ready",
  doing: {
    copy: (items: string) => `Copying ${items}`,
    move: (items: string) => `Moving ${items}`,
    recycle: (items: string) => `Deleting ${items}`,
    delete: (items: string) => `Deleting ${items} permanently`,
    rename: (items: string) => `Renaming ${items}`,
    new: (items: string) => `Creating ${items}`,
    undo: (_items: string) => "Undoing",
  } satisfies Record<Kind, (items: string) => string>,
  whatIsGoingOn: "What is going on",
  doneOf: (done: string, all: string) => `${done} of ${all}`,
  percent: (shown: string) => `${shown}%`,
  stop: "Stop",
  stopped: {
    copy: "Stopped. What was copied is still there, and Ctrl+Z takes it away.",
    move: "Stopped. What was moved stays where it is now, and Ctrl+Z moves it back.",
    recycle: "Stopped. What was deleted is in the Recycle Bin, and Ctrl+Z brings it back.",
    delete: "Stopped. What was deleted before that can't be brought back.",
    rename: "Stopped.",
    new: "Stopped.",
    undo: "Stopped. What was undone before that stays undone.",
  } satisfies Record<Kind, string>,
  stoppedBefore: "Stopped before anything was done.",
  notDone: {
    copy: (name: string) => `"${name}" wasn't copied.`,
    move: (name: string) => `"${name}" wasn't moved.`,
    recycle: (name: string) => `"${name}" wasn't deleted.`,
    delete: (name: string) => `"${name}" wasn't deleted.`,
    rename: (name: string) => `"${name}" wasn't renamed.`,
    new: (name: string) => `"${name}" wasn't created.`,
    undo: (name: string) => `Undo didn't work for "${name}".`,
  } satisfies Record<Kind, (name: string) => string>,
  reasons: {
    in_use: "Another program has it open. Close it there and try again.",
    forbidden: "You aren't allowed to change it, or the drive can only be read.",
    gone: "It isn't there any more. It was moved, renamed or deleted.",
    full: "There isn't enough room on the drive. Make some and try again.",
    exists: "That name is already in this folder. Choose another one.",
    into_itself: "A folder can't be put into itself. Choose another folder.",
    still_going:
      "The last action is still going on. Wait until it is done, or stop it at the bottom right.",
    busy: "Klarsyn isn't done with it yet. Wait until the last action is done, and try again.",
    changed: "It was changed in the meantime, so it was left alone. Look at it and try again.",
    only_copied: "It was copied, but the original is still there too.",
    not_on_disk:
      "What was copied isn't a file on a drive. If it is in a zip file, unpack that first.",
    bad_name:
      "Windows doesn't allow that name. Leave out \\ / : * ? \" < > | and a dot at the end, or choose another one.",
  } satisfies Record<Exclude<Reason, object>, string>,
  windowsSays: (reason: string) => `Windows says: ${reason}`,
  othersFailed: (count: number) =>
    count === 1 ? "1 other was left out too." : `${count} others were left out too.`,
  showThem: "Show them",
  andMore: (count: number) => `And ${count} more.`,

  gone: (name: string) => `"${name}" isn't there any more. It was moved, renamed or deleted.`,
  tooLong: (name: string) =>
    `The path of "${name}" is too long for the program that opens it. Show it in its folder, and move it to a shorter path.`,
  refused: (name: string, reason: string) => `Windows couldn't open "${name}": ${reason}`,
  settingsBroken:
    "Your settings couldn't be read, so Klarsyn started with the standard ones. The old file is kept as settings.broken.json.",
  settingsNotSaved: (reason: string) => `Your settings couldn't be saved: ${reason}`,
};

export type Text = typeof en;
