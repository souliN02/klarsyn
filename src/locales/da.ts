import type { Text } from "./en";

export const da: Text = {
  minimise: "Minimer",
  maximise: "Maksimer",
  restore: "Gendan",
  close: "Luk",
  settings: "Indstillinger",
  language: "Sprog",

  search: "Søg efter filer og mapper",
  clear: "Ryd",
  resultsFor: (query) => `Resultater for ${query}`,
  names: "Navne",
  systemFolders: "System- og programmapper",
  files: (count, shown) => (count === 1 ? "1 fil" : `${shown} filer`),
  showInFolder: "Vis i mappen (Ctrl+Enter)",
  nothingFound: (query) => `Ingen filer eller mapper har "${query}" i navnet.`,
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
  notRunning: "Søgetjenesten kører ikke.",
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
