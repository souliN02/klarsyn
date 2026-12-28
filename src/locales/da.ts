import type { Text } from "./en";

export const da: Text = {
  minimise: "Minimer",
  maximise: "Maksimer",
  restore: "Gendan",
  close: "Luk",
  settings: "Indstillinger",
  language: "Sprog",

  back: "Tilbage (Alt+Venstre)",
  forward: "Frem (Alt+Højre)",
  address: "Adresse",
  typeAddress: "Skriv en adresse (Ctrl+L)",
  noAddress: (typed) => `Der er ingen fil eller mappe, der hedder "${typed}".`,
  pin: "Fastgør i sidepanelet",
  unpin: "Fjern fra sidepanelet",
  pinned: "Fastgjort",
  drives: "Drev",
  used: (used, total) => `${used} af ${total} er brugt`,
  view: "Visning",
  foldersFirst: "Mapper først",
  hiddenFiles: "Skjulte filer",

  name: "Navn",
  modified: "Ændret",
  size: "Størrelse",
  sortBy: (column) => `Sortér efter ${column.toLowerCase()}`,
  filesIn: "Filer i mappen",
  items: (count, shown) => (count === 1 ? "1 element" : `${shown} elementer`),
  leftOut: (count, shown) => (count === 1 ? "1 skjult" : `${shown} skjulte`),
  selected: (shown) => `${shown} valgt`,
  readingFolder: "Læser mappen",
  emptyFolder: "Mappen er tom.",
  onlyHidden: "Der er kun skjulte filer i mappen.",
  closedFolder: "Du har ikke adgang til denne mappe.",
  goneFolder: "Mappen findes ikke længere. Den er flyttet, omdøbt eller slettet.",
  refusedFolder: (reason) => `Windows kunne ikke åbne mappen: ${reason}`,
  moreInFolder: (shown) => `Kun de første ${shown} vises. Søg i mappen for at finde resten.`,

  search: "Søg efter filer og mapper",
  clear: "Ryd",
  howToSearch: "Sådan søger du",
  everywhere: "Overalt",
  thisFolder: "Denne mappe",
  searchEverywhere: "Søg overalt (Ctrl+F)",
  searchHere: "Søg kun i denne mappe (Ctrl+Shift+F)",
  resultsFor: (query) => `Resultater for ${query}`,
  resultsIn: (query, folder) => `Resultater for ${query} i ${folder}`,
  names: "Navne",
  systemFolders: "System- og programmapper",
  files: (count, shown) => (count === 1 ? "1 fil" : `${shown} filer`),
  showInFolder: "Vis i mappen (Ctrl+Enter)",
  nothingFound: (query) => `Ingen filer eller mapper har "${query}" i navnet.`,
  nothingFoundIn: (query, folder) =>
    `Ingen filer eller mapper i ${folder} har "${query}" i navnet.`,
  goneRow: "Filen findes ikke længere.",
  moreThanShown: (shown) => `Kun de første ${shown} vises. Skriv mere for at finde resten.`,

  start: "Skriv en del af et navn",
  examples: [
    ["budget 2026", "Begge ord, i vilkårlig rækkefølge"],
    ["ext:pdf,docx", "Kun disse filtyper"],
    ["kind:folder", "Kun mapper"],
    ["in:Skole", "Kun i mapper, der hedder Skole"],
    ["not:gammel", 'Intet med "gammel" i navnet'],
  ],

  upToDate: (names) => `${names} navne, opdateret`,
  building: (percent) =>
    `Læser drevet, ${percent} % færdig. Der kan mangle filer i resultaterne indtil da.`,
  catchingUp: (changes) => `Mangler at indlæse ${changes} ændringer`,
  failed: (drive) => `${drive} kan ikke læses, så filerne på drevet mangler i resultaterne.`,
  connecting: "Opretter forbindelse til søgetjenesten",
  notRunning: "Søgetjenesten kører ikke, så der søges kun i denne mappe.",
  walking: (names) =>
    `Læser mappen, ${names} navne indtil nu. Der kan stadig mangle filer i resultaterne.`,
  walked: (names) => `${names} navne i denne mappe`,
  closedFolders: (count, shown) =>
    count === 1
      ? "1 mappe kan ikke åbnes, så filerne i den mangler i resultaterne."
      : `${shown} mapper kan ikke åbnes, så filerne i dem mangler i resultaterne.`,
  startService: "Start den (kræver administrator)",
  otherVersion: "Søgetjenesten er fra en anden version af Klarsyn, så den skal startes igen.",
  restartService: "Start den igen (kræver administrator)",
  notStarted: "Søgetjenesten kunne ikke startes. Det hjælper som regel at installere Klarsyn igen.",

  gone: (name) => `"${name}" findes ikke længere. Den er flyttet, omdøbt eller slettet.`,
  tooLong: (name) =>
    `Stien til "${name}" er for lang til det program, der skal åbne den. Vis den i mappen, og flyt den til en kortere sti.`,
  refused: (name, reason) => `Windows kunne ikke åbne "${name}": ${reason}`,
  settingsBroken:
    "Dine indstillinger kunne ikke læses, så Klarsyn startede med standardindstillingerne. Den gamle fil er gemt som settings.broken.json.",
  settingsNotSaved: (reason) => `Dine indstillinger kunne ikke gemmes: ${reason}`,
};
