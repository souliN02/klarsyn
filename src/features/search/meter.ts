/** Measures how long it takes from a key press until its rows are on the screen. */
export class Meter {
  readonly #waiting: number[] = [];
  readonly #times: number[] = [];

  /** `time` is when the key was pressed, as the event says it. */
  pressed(time: number) {
    this.#waiting.push(time);
  }

  /** The rows for everything typed so far are painted, or for something typed later. */
  painted(time: number) {
    this.#times.push(...this.#waiting.splice(0).map((pressed) => time - pressed));
    this.#times.splice(0, this.#times.length - 100);
  }

  /** The time that 95 of the last 100 key presses stayed under. */
  result() {
    const sorted = this.#times.toSorted((a, b) => a - b);
    const last = this.#times.at(-1);
    const most = sorted[Math.ceil(sorted.length * 0.95) - 1];
    if (last === undefined || most === undefined) return null;
    return { last: Math.round(last), most: Math.round(most), keys: sorted.length };
  }
}

/** Section 14 wants the time from a key press to the rows on the screen. Only in development. */
export const meter = import.meta.env.DEV ? new Meter() : null;

/** Waits until the browser has painted what React has just changed. */
export function afterPaint(then: () => void) {
  requestAnimationFrame(() => {
    const channel = new MessageChannel();
    channel.port1.onmessage = then;
    channel.port2.postMessage(null);
  });
}
