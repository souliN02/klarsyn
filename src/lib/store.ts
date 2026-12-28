import { useSyncExternalStore } from "react";

/** Something that lives outside of React. The window follows its view. */
export class Store<View extends object> {
  view: View;
  readonly #listeners = new Set<() => void>();

  constructor(view: View) {
    this.view = view;
  }

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  protected show(change: Partial<View>) {
    this.view = { ...this.view, ...change };
    for (const listener of this.#listeners) listener();
  }
}

export const useView = <View extends object>(store: Store<View>) =>
  useSyncExternalStore(store.subscribe, () => store.view);
