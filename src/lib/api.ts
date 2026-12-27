import { getCurrentWindow } from "@tauri-apps/api/window";

export const showWindow = () => getCurrentWindow().show();
export const minimiseWindow = () => getCurrentWindow().minimize();
export const toggleMaximiseWindow = () => getCurrentWindow().toggleMaximize();
export const closeWindow = () => getCurrentWindow().close();

/** Tells whether the window is maximised, now and after every resize. Returns a function that stops it. */
export function watchMaximised(tell: (maximised: boolean) => void) {
  const appWindow = getCurrentWindow();
  const check = () => appWindow.isMaximized().then(tell);
  check();
  const stop = appWindow.onResized(check);
  return () => {
    stop.then((unlisten) => unlisten());
  };
}
