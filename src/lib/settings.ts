import type * as api from "./api";
import type { Arrangement } from "./rust/Arrangement";
import type { Settings } from "./rust/Settings";
import type { Sorting } from "./rust/Sorting";
import { Store } from "./store";

const BY_NAME: Sorting = { by: "name", descending: false };

/** Only until the real ones are read, which is before anybody sees the window. */
const START: Settings = {
  version: 1,
  language: "en",
  tabs: [],
  tab: 0,
  pinned: [],
  folders_first: true,
  hidden_files: false,
  sorted: {},
};

type Api = Pick<typeof api, "loadSettings" | "saveSettings">;

/** What the user has chosen. */
export class Choices extends Store<{ settings: Settings }> {
  readonly #api: Api;
  readonly #notSaved: (reason: string) => void;
  #saved: Promise<void> = Promise.resolve();

  /** `notSaved` is told why something couldn't be saved. The choice counts until the app closes. */
  constructor(api: Api, notSaved: (reason: string) => void) {
    super({ settings: START });
    this.#api = api;
    this.#notSaved = notSaved;
  }

  load = async () => {
    const loaded = await this.#api.loadSettings();
    this.show({ settings: loaded.settings });
    return loaded;
  };

  change = (change: Partial<Settings>) => {
    const settings = { ...this.view.settings, ...change };
    this.show({ settings });
    // One after the other, or an older choice could be saved last
    const save = () => this.#api.saveSettings(settings);
    this.#saved = this.#saved.then(save).catch((reason: unknown) => this.#notSaved(String(reason)));
    return this.#saved;
  };

  arrangement = (folder: string): Arrangement => {
    const { settings } = this.view;
    return {
      sorting: settings.sorted[folder] ?? BY_NAME,
      folders_first: settings.folders_first,
      hidden_files: settings.hidden_files,
    };
  };

  /** Every folder remembers its own order. Only the ones that aren't sorted by name are saved. */
  sort = (folder: string, sorting: Sorting) => {
    const { [folder]: _, ...others } = this.view.settings.sorted;
    const isUsual = sorting.by === BY_NAME.by && !sorting.descending;
    return this.change({ sorted: isUsual ? others : { ...others, [folder]: sorting } });
  };
}
