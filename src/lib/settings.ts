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
  folder: "C:\\",
  pinned: [],
  folders_first: true,
  hidden_files: false,
  sorted: {},
};

type Api = Pick<typeof api, "loadSettings" | "saveSettings">;

/** What the user has chosen. */
export class Choices extends Store<{ settings: Settings }> {
  readonly #api: Api;
  #saved: Promise<void> = Promise.resolve();

  constructor(api: Api) {
    super({ settings: START });
    this.#api = api;
  }

  load = async () => {
    const loaded = await this.#api.loadSettings();
    this.show({ settings: loaded.settings });
    return loaded;
  };

  /** Fails with the reason when it can't be saved. The choice counts until the app is closed. */
  change = (change: Partial<Settings>) => {
    const settings = { ...this.view.settings, ...change };
    this.show({ settings });
    // One after the other, or an older choice could be saved last
    const save = () => this.#api.saveSettings(settings);
    this.#saved = this.#saved.then(save, save);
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
