import { ArrowsClockwiseIcon, CheckCircleIcon, WarningCircleIcon } from "@phosphor-icons/react";
import { type ReactNode, useEffect, useState } from "react";
import { type Speech, useLanguage } from "../../lib/language";
import type { Problem } from "../../lib/rust/Problem";
import type { State } from "../../lib/rust/State";
import type { Status } from "../../lib/rust/Status";
import type { Walked } from "../../lib/rust/Walked";
import { afterPaint, meter } from "./meter";

/** One line that always says how complete the results are. */
export function describe({ text, number }: Speech, names: number, state: State) {
  if (state === "up_to_date") return text.upToDate(number(names));
  if ("building" in state) return text.building(state.building);
  if ("catching_up" in state) return text.catchingUp(number(state.catching_up));
  return text.failed(state.failed);
}

/** Why nothing can be found, and the way out of it. */
export function Trouble({ problem, onStart }: { problem: Problem; onStart: () => void }) {
  const { text } = useLanguage();
  const isStopped = problem === "not_running";
  return (
    <div className="flex flex-wrap items-center gap-2 text-ink">
      <WarningCircleIcon size={16} weight="fill" className="shrink-0 text-danger" />
      <span>{isStopped ? text.notRunning : text.otherVersion}</span>
      <button
        type="button"
        onClick={onStart}
        className="rounded-row bg-row-on px-2.5 py-0.5 font-medium hover:bg-row-on/60"
      >
        {isStopped ? text.startService : text.restartService}
      </button>
    </div>
  );
}

/** How much of the folder was seen, when the app had to go through it itself. */
export function WalkLine({ walked, isDone }: { walked: Walked; isDone: boolean }) {
  const { text, number } = useLanguage();
  const names = number(walked.names);
  return (
    <span>
      {isDone ? text.walked(names) : text.walking(names)}
      {walked.closed > 0 && `. ${text.closedFolders(walked.closed, number(walked.closed))}`}
    </span>
  );
}

/** Always says how complete the results are. */
export function StatusLine({ status, children }: { status: Status | null; children: ReactNode }) {
  const speech = useLanguage();
  return (
    <>
      <StateIcon state={status?.state} />
      <span>{status ? describe(speech, status.names, status.state) : speech.text.connecting}</span>
      {children}
    </>
  );
}

/** How long it took until the rows were on the screen. `list` has another number for every search. */
export function MeterLine({ list }: { list: number }) {
  const [, setMeasured] = useState(0);
  // Every new list is painted once
  useEffect(() => {
    if (list === 0) return; // only the older results are gone
    afterPaint(() => {
      meter?.painted(performance.now());
      setMeasured(performance.now());
    });
  }, [list]);
  const measured = meter?.result();
  if (!measured) return null;
  const { last, most, keys } = measured;
  return (
    <span className="ml-4 tabular-nums">{`${last} ms, 95% of ${keys} keys within ${most} ms`}</span>
  );
}

function StateIcon({ state }: { state: State | undefined }) {
  if (state === "up_to_date") {
    return <CheckCircleIcon size={16} weight="fill" className="shrink-0" />;
  }
  if (state && "failed" in state) {
    return <WarningCircleIcon size={16} weight="fill" className="shrink-0 text-danger" />;
  }
  return <ArrowsClockwiseIcon size={16} className="shrink-0" />;
}
