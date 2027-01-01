import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { Actions } from "./features/actions/actions";
import { Pane } from "./features/browse/pane";
import { Drag } from "./features/drag/drag";
import { Service } from "./features/search/service";
import { Tabs } from "./features/tabs/tabs";
import * as api from "./lib/api";
import { Choices } from "./lib/settings";
import { followWindowsTheme } from "./lib/theme";
import "./index.css";

followWindowsTheme();

// Here and not in the app, so they stay the same when Vite loads changed code into the window
let tabs: Tabs | undefined;
const notSaved = (reason: string) => tabs?.pane.tell((text) => text.settingsNotSaved(reason));
const choices = new Choices(api, notSaved);
const service = new Service(api);

/** Done when the window is drawn for the first time. */
const draw = (root: HTMLElement, tabs: Tabs, actions: Actions, drag: Drag) =>
  new Promise<void>((done) => {
    createRoot(root).render(
      <StrictMode>
        <App {...{ tabs, choices, service, actions, drag }} onDrawn={done} />
      </StrictMode>,
    );
  });

async function start(root: HTMLElement) {
  // Without settings there is still the usual window
  const loaded = await choices.load().catch(() => null);
  const makePane = (folder: string) => new Pane(api, choices.arrangement, folder);
  tabs = new Tabs(choices.view.settings, makePane, choices.change);
  if (loaded?.was_broken) tabs.pane.tell((text) => text.settingsBroken);
  const actions = new Actions(api, tabs);
  const drag = new Drag(api, actions.start, tabs.goTo);
  api.watchDrags(drag.hear);
  // At the same time, or the window would be there a tenth of a second later. Until then it is
  // hidden, so nobody sees it empty
  await Promise.all([tabs.wake(), draw(root, tabs, actions, drag)]);
  api.showWindow();
}

const root = document.getElementById("root");
if (root) start(root);
