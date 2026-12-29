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

  gone: (name: string) => `"${name}" isn't there any more. It was moved, renamed or deleted.`,
  tooLong: (name: string) =>
    `The path of "${name}" is too long for the program that opens it. Show it in its folder, and move it to a shorter path.`,
  refused: (name: string, reason: string) => `Windows couldn't open "${name}": ${reason}`,
  settingsBroken:
    "Your settings couldn't be read, so Klarsyn started with the standard ones. The old file is kept as settings.broken.json.",
  settingsNotSaved: (reason: string) => `Your settings couldn't be saved: ${reason}`,
};

export type Text = typeof en;
