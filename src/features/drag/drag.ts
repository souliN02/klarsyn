import type * as api from "../../lib/api";
import type { Action } from "../../lib/rust/Action";
import type { Dragged } from "../../lib/rust/Dragged";
import type { Items } from "../../lib/rust/Items";
import type { Landing } from "../../lib/rust/Landing";
import { Store } from "../../lib/store";

/** Whoever clicks moves the mouse a little too. In pixels. */
const FAR = 4;
/** How long files must be held over a tab before it opens. */
const HOLD = 600;

type Api = Pick<typeof api, "startDrag" | "aim">;

type DragView = {
  /** Where the pointer is, in the window. */
  x: number;
  y: number;
  files: number;
  /** What happens when they are dropped now. Nothing when they can't be dropped here. */
  landing: Landing | null;
};

const NOTHING: DragView = { x: 0, y: 0, files: 0, landing: null };

/**
 * Files that are dragged out of the window or over it. An element with a folder in `data-drop` takes
 * files, and gets `data-target` while they would go there. One with the number of a tab in `data-tab`
 * opens it.
 */
export class Drag extends Store<DragView> {
  readonly #api: Api;
  readonly #act: (action: Action) => void;
  readonly #openTab: (tab: number) => void;
  #target: HTMLElement | null = null;
  #tab: string | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  /** The folder under the pointer, and the one that Rust knows about. */
  #folder: string | null = null;
  #told: string | null = null;
  #isTelling = false;

  /** `act` is called after a drop, and `openTab` when files are held over a tab. */
  constructor(api: Api, act: (action: Action) => void, openTab: (tab: number) => void) {
    super(NOTHING);
    this.#api = api;
    this.#act = act;
    this.#openTab = openTab;
  }

  /** The mouse was pressed on a row. `items` is only asked for when it moves on from there. */
  press = (
    {
      button,
      clientX,
      clientY,
      target,
    }: Pick<MouseEvent, "button" | "clientX" | "clientY" | "target">,
    items: () => Items,
  ) => {
    if (button !== 0 || (target as Element).closest("button, input")) return;
    const held = new AbortController();
    const { signal } = held;
    const onMove = (event: MouseEvent) => {
      const isHeld = (event.buttons & 1) === 1;
      if (isHeld && Math.hypot(event.clientX - clientX, event.clientY - clientY) <= FAR) return;
      held.abort();
      if (isHeld) this.#start(items());
    };
    window.addEventListener("mousemove", onMove, { signal });
    window.addEventListener("mouseup", () => held.abort(), { signal });
  };

  #start(items: Items) {
    // The browser calls it a click when the button is let go, and that would change the selection.
    // One that comes from a key has the number 0
    const over = new AbortController();
    const { signal } = over;
    const capture = true;
    const onClick = (event: MouseEvent) => {
      if (event.detail > 0) event.stopPropagation();
    };
    window.addEventListener("click", onClick, { capture, signal });
    window.addEventListener("mousedown", () => over.abort(), { capture, signal });
    // Meanwhile Escape only ends the drag, and Ctrl and Shift only change what it does
    const keys = new AbortController();
    const onKey = (event: KeyboardEvent) => event.stopPropagation();
    window.addEventListener("keydown", onKey, { capture, signal: keys.signal });
    // When it fails, the files are where they were, and whoever drags them sees that
    const isOver = () => keys.abort();
    this.#api.startDrag(items).then(isOver, isOver);
  }

  /** Rust tells what happens to files over the window. */
  hear = (dragged: Dragged) => {
    if (dragged.is === "left") {
      this.#end();
      return;
    }
    const [x, y] = [dragged.x / devicePixelRatio, dragged.y / devicePixelRatio];
    const under = document.elementFromPoint(x, y);
    const target = under?.closest<HTMLElement>("[data-drop]") ?? null;
    const folder = target?.dataset.drop || null;
    // It can still be about the folder that the pointer was over before
    const landing = dragged.landing?.into === folder ? dragged.landing : null;
    if (dragged.is === "dropped") {
      const shown = this.view.landing;
      this.#end();
      // Files only go where the window has said that they would
      const isShown = landing && shown?.into === landing.into && shown.do === landing.do;
      if (isShown) this.#act({ ...landing, items: "dropped" });
      return;
    }
    this.#mark(landing && target);
    this.#hold(under?.closest<HTMLElement>("[data-tab]")?.dataset.tab ?? null);
    this.#aim(folder);
    this.show({ x, y, files: dragged.files, landing });
  };

  #end() {
    this.#mark(null);
    this.#hold(null);
    // Rust has forgotten it as well
    this.#folder = null;
    this.#told = null;
    this.show(NOTHING);
  }

  #mark(target: HTMLElement | null) {
    if (target === this.#target) return;
    this.#target?.removeAttribute("data-target");
    target?.setAttribute("data-target", "");
    this.#target = target;
  }

  #hold(tab: string | null) {
    if (tab === this.#tab) return;
    this.#tab = tab;
    clearTimeout(this.#timer);
    if (tab !== null) this.#timer = setTimeout(() => this.#openTab(Number(tab)), HOLD);
  }

  /** One after the other, or an older folder could arrive after a newer one. */
  async #aim(folder: string | null) {
    this.#folder = folder;
    if (this.#isTelling) return;
    this.#isTelling = true;
    while (this.#told !== this.#folder) {
      this.#told = this.#folder;
      await this.#api.aim(this.#told).catch(() => {}); // then nothing can be dropped there
    }
    this.#isTelling = false;
  }
}
