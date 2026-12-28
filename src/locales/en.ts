export const en = {
  minimise: "Minimise",
  maximise: "Maximise",
  restore: "Restore",
  close: "Close",
  settings: "Settings",
  language: "Language",

  search: "Search for files and folders",
  clear: "Clear",
  resultsFor: (query: string) => `Results for ${query}`,
  names: "Names",
  systemFolders: "System and app folders",
  files: (count: number, shown: string) => (count === 1 ? "1 file" : `${shown} files`),
  showInFolder: "Show in folder (Ctrl+Enter)",
  nothingFound: (query: string) => `No file or folder has "${query}" in its name.`,
  goneRow: "This file isn't there any more.",
  moreThanShown: (shown: string) =>
    `Only the first ${shown} are shown. Type more to find the rest.`,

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
  notRunning: "The search service isn't running.",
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
