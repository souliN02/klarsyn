import { useId } from "react";
import { type Speech, useLanguage } from "../../lib/language";
import type { Job } from "../../lib/rust/Job";
import { useView } from "../../lib/store";
import type { Actions } from "./actions";

/** What a job does, without how far it is. */
function describe({ text, number }: Speech, { kind, stage }: Job) {
  if (stage.is !== "working") return text.preparing;
  return text.doing[kind](text.items(stage.all.files, number(stage.all.files)));
}

/** From 0 to 1. Copying takes as long as there are bytes, and everything else as there are files. */
function partOf({ kind, stage }: Job) {
  if (stage.is !== "working") return 0;
  const { done, all } = stage;
  const isCopied = (kind === "copy" || kind === "move") && all.bytes > 0;
  return isCopied ? done.bytes / all.bytes : done.files / Math.max(1, all.files);
}

/** Tells programs that read aloud what is going on. How far it is would be too much. */
export function JobNews({ actions }: { actions: Actions }) {
  const speech = useLanguage();
  const [first] = useView(actions).slow;
  return (
    <div role="status" className="sr-only">
      {first && describe(speech, first)}
    </div>
  );
}

type JobPillProps = {
  actions: Actions;
  /** The button is gone soon, so the keys need another place. */
  onStop: () => void;
};

/** What takes longer than a moment, and how far it is. A click shows all of it. */
export function JobPill({ actions, onStop }: JobPillProps) {
  const speech = useLanguage();
  const { text, number } = speech;
  const { jobs, slow } = useView(actions);
  const details = useId();
  const [first] = slow;
  if (!first) return null;
  const percent = text.percent(number(Math.floor(partOf(first) * 100)));
  return (
    <div className="relative z-10 h-0">
      <button
        type="button"
        title={text.whatIsGoingOn}
        popoverTarget={details}
        className="glass absolute right-3 bottom-3 flex h-9 max-w-[calc(100%-24px)] items-center gap-3 rounded-control bg-[rgb(from_var(--sheet)_r_g_b)]! px-3.5 pb-0.5 hover:bg-[color-mix(in_srgb,rgb(from_var(--sheet)_r_g_b),var(--ink)_6%)]!"
      >
        <span className="truncate">{describe(speech, first)}</span>
        {first.stage.is === "working" && <span className="tabular-nums">{percent}</span>}
        {jobs.length > 1 && <span className="tabular-nums">+{number(jobs.length - 1)}</span>}
        <span className="absolute inset-x-3.5 bottom-1 h-0.5 overflow-hidden rounded-mark">
          <Bar part={partOf(first)} />
        </span>
      </button>
      <div
        id={details}
        popover="auto"
        className="glass glass-over-content inset-auto m-0 mb-2 w-90 max-w-[calc(100vw-32px)] rounded-control p-4 text-ink opacity-0 transition-opacity duration-150 [position-area:top_span-left] open:opacity-100 motion-reduce:transition-none starting:open:opacity-0"
      >
        <ul aria-label={text.whatIsGoingOn} className="grid gap-4">
          {jobs.map((job) => (
            <JobLine
              key={job.id}
              job={job}
              onStop={() => {
                actions.stop(job.id);
                onStop();
              }}
            />
          ))}
        </ul>
      </div>
    </div>
  );
}

function JobLine({ job, onStop }: { job: Job; onStop: () => void }) {
  const speech = useLanguage();
  const { text, number, size } = speech;
  const { stage } = job;
  const what = describe(speech, job);
  const part = partOf(job);
  return (
    <li className="grid gap-2">
      <div className="flex items-center gap-3">
        <span className="min-w-0 flex-1 truncate font-semibold">{what}</span>
        <button
          type="button"
          aria-label={`${text.stop}: ${what}`}
          onClick={onStop}
          className="-my-1 h-7 shrink-0 rounded-row bg-row-on px-3 font-medium text-second"
        >
          {text.stop}
        </button>
      </div>
      <div
        role="progressbar"
        aria-label={what}
        aria-valuenow={Math.floor(part * 100)}
        className="h-1 overflow-hidden rounded-mark"
      >
        <Bar part={part} />
      </div>
      {stage.is === "working" && (
        <div className="grid gap-0.5 text-second tabular-nums">
          <span className="truncate">{stage.name}</span>
          <span className="flex justify-between gap-3">
            <span>
              {text.doneOf(
                number(stage.done.files),
                text.items(stage.all.files, number(stage.all.files)),
              )}
            </span>
            {stage.all.bytes > 0 && (
              <span>{text.doneOf(size(stage.done.bytes), size(stage.all.bytes))}</span>
            )}
          </span>
        </div>
      )}
    </li>
  );
}

const Bar = ({ part }: { part: number }) => (
  <span className="block h-full bg-ink-2/25">
    <span className="block h-full rounded-mark bg-ink-2" style={{ width: `${part * 100}%` }} />
  </span>
);
