import type * as api from "../../lib/api";
import { nameOf } from "../../lib/paths";
import type { Action } from "../../lib/rust/Action";
import type { Answer } from "../../lib/rust/Answer";
import type { Job } from "../../lib/rust/Job";
import type { Kind } from "../../lib/rust/Kind";
import type { Outcome } from "../../lib/rust/Outcome";
import type { Question } from "../../lib/rust/Question";
import type { Reason } from "../../lib/rust/Reason";
import { Store } from "../../lib/store";
import type { Text } from "../../locales/en";
import { isSearch, type List } from "../browse/list";
import type { Pane } from "../browse/pane";
import { shownIn, type Tab } from "../tabs/tabs";

/** How often the window asks how far the jobs are. */
const LOOK = 100;
/** Only a job that takes longer than this is worth a pill. */
const SLOW = 500;

type Api = Pick<typeof api, "startAction" | "jobs" | "answerJob" | "stopJob">;

/** What is on the screen. */
type Screen = { readonly tab: Tab; readonly pane: Pane };

/** A job that isn't done yet. */
type Going = {
  action: Action;
  /** The list that it was started in, and when. */
  list: List;
  startedAt: number;
  job: Job;
  /** When `job` was true. What Rust was asked before that is older, so it says nothing new. */
  asOf: number;
  /** Since when it is at work. A question stops that clock. */
  since: number;
  /** Rust has an answer to the question, and hasn't said yet what comes next. */
  isAnswered: boolean;
  /** Somebody wants no more of it, so there are no more questions either. */
  isStopped: boolean;
};

/** The question that somebody must answer first. */
export type Asked = { job: number; question: Question };

type ActionsView = {
  jobs: Job[];
  /** The ones that take so long that the window shows them. */
  slow: Job[];
  asked: Asked | null;
};

/** What was left out, and why. Each of the others has a line of its own. */
function whatFailed(text: Text, kind: Kind, { failed, failures }: Outcome) {
  const [first, ...others] = failed;
  if (!first) return "";
  const say = (why: Reason) =>
    typeof why === "object" ? text.windowsSays(why.refused) : text.reasons[why];
  const { name, reason } = first;
  // It is about the folder that everything should go to, or about the job itself
  if (name === "") return reason === "gone" ? text.goneFolder : say(reason);
  const many = failures > 1 ? [text.othersFailed(failures - 1)] : [];
  const unnamed = failures - failed.length;
  return [
    [text.notDone[kind](name), say(reason), ...many].join(" "),
    ...others.map(({ name, reason }) => `${name}: ${say(reason)}`),
    ...(others.length > 0 && unnamed > 0 ? [text.andMore(unnamed)] : []),
  ].join("\n");
}

/** Everything that is done to files. Rust does it, and this follows how far it is. */
export class Actions extends Store<ActionsView> {
  readonly #api: Api;
  readonly #screen: Screen;
  readonly #going = new Map<number, Going>();
  /** Done when Rust has given every action a number. */
  #starting: Promise<unknown> = Promise.resolve();
  #isWatching = false;

  constructor(api: Api, screen: Screen) {
    super({ jobs: [], slow: [], asked: null });
    this.#api = api;
    this.#screen = screen;
  }

  /** Whoever selects something after `startedAt` keeps that, and not the new files. */
  start = async (action: Action, startedAt = performance.now(), list = this.#screen.pane.list) => {
    this.#screen.pane.tell(null);
    const start = async () => {
      const job = await this.#api.startAction(action);
      const asOf = performance.now();
      const since = startedAt;
      const [isAnswered, isStopped] = [false, false];
      const going = { action, list, startedAt, job, asOf, since, isAnswered, isStopped };
      this.#going.set(job.id, going);
      return going;
    };
    const starting = start();
    this.#starting = Promise.allSettled([this.#starting, starting]);
    const going = await starting.catch((reason: unknown) => String(reason));
    if (typeof going === "string") {
      if (action.do === "rename") list.stopNaming();
      this.#screen.pane.tell((text) => text.windowsSays(going));
    } else if (going.job.stage.is === "done") {
      await this.#finish(going, going.job.stage);
    } else {
      this.#tell();
      this.#watch();
      await this.look();
    }
  };

  /**
   * Changes the name of a file to what was typed in its row. `since` is when somebody left the
   * field, and the list can be somewhere else by now.
   */
  saveName = async (list: List, since?: number, naming = list.view.naming) => {
    // The field that loses the keys saves as well, and it can have been drawn before this began
    const now = list.view.naming;
    const isSaving = now?.state === "saving" && now.path === naming?.path;
    if (!naming || naming.state === "saving" || isSaving) return;
    const { path, typed } = naming;
    // Windows takes no notice of spaces around a name either
    const name = typed.trim();
    const old = nameOf(path);
    if (name === "" || name === old || typed === old) {
      list.stopNaming();
      return;
    }
    list.changeNaming({ state: "saving" });
    await this.start({ do: "rename", path, name }, since, list);
  };

  /** `forAll` gives the same answer to the other questions like this one. */
  answer = async (job: number, answer: Answer, forAll = false) => {
    const going = this.#going.get(job);
    // The next question can be another one, and nobody has read that yet
    if (!going || going.isAnswered) return;
    going.isAnswered = true;
    await this.#say(going, () => this.#api.answerJob(job, answer, forAll));
  };

  stop = async (job: number) => {
    const going = this.#going.get(job);
    if (!going || going.isStopped) return;
    going.isStopped = true;
    this.#tell();
    await this.#say(going, () => this.#api.stopJob(job));
  };

  /** Every list on the screen looks for changes now, and not only at its next turn. */
  look = async () => {
    await Promise.all(this.#lists().map((list) => list.checkAgain()));
  };

  #lists = () => shownIn(this.#screen.tab).map((pane) => pane.list);

  /** What Rust was asked before it has heard this doesn't count, or the question would come back. */
  async #say(going: Going, say: () => Promise<void>) {
    going.asOf = Number.POSITIVE_INFINITY;
    try {
      await say();
    } finally {
      going.asOf = performance.now();
    }
    await this.#ask();
  }

  async #watch() {
    if (this.#isWatching) return;
    this.#isWatching = true;
    try {
      while (this.#going.size > 0) {
        await new Promise((done) => setTimeout(done, LOOK));
        await this.#ask();
      }
    } finally {
      this.#isWatching = false;
    }
  }

  async #ask() {
    const askedAt = performance.now();
    const jobs = await this.#api.jobs();
    // Rust can know a job before this window has heard its number
    await this.#starting;
    for (const job of jobs) {
      const going = this.#going.get(job.id);
      if (!going) continue;
      if (job.stage.is === "done") {
        // Rust says this only once, so it counts also when the question was an old one
        this.#finish(going, job.stage);
      } else if (askedAt >= going.asOf) {
        if (going.job.stage.is === "asking") going.since = askedAt;
        Object.assign(going, { job, asOf: askedAt, isAnswered: false });
      }
    }
    // A job that Rust doesn't know any more would stay on the screen for ever
    for (const [id, { asOf }] of this.#going) {
      if (askedAt >= asOf && !jobs.some((job) => job.id === id)) this.#going.delete(id);
    }
    this.#tell();
  }

  #tell() {
    const all = [...this.#going.values()];
    const isSlow = ({ job, since }: Going) =>
      job.stage.is !== "asking" && performance.now() - since > SLOW;
    const asking = all.flatMap(({ job: { id, stage }, isStopped }) =>
      stage.is === "asking" && !isStopped ? [{ job: id, question: stage.question }] : [],
    );
    // Somebody can have the mouse on "Delete" already, so no other job may ask in its place
    const asked = asking.find(({ job }) => job === this.view.asked?.job) ?? asking[0] ?? null;
    const jobs = all.map(({ job }) => job);
    this.show({ jobs, slow: all.filter(isSlow).map(({ job }) => job), asked });
  }

  async #finish({ action, list, startedAt, job }: Going, outcome: Outcome) {
    const { made, failures, was_stopped, can_undo } = outcome;
    const { id, kind } = job;
    this.#going.delete(id);
    this.#tell();

    const { naming } = list.view;
    const isNaming =
      action.do === "rename" && naming?.state === "saving" && naming.path === action.path;
    // Before the first file was touched there is nothing to say about one that was stopped
    const wasStopped = was_stopped && (job.stage.is === "working" || can_undo);
    const isLost = kind === "delete" || kind === "undo";
    const whatIsLeft = (text: Text) =>
      can_undo || isLost ? text.stopped[kind] : text.stoppedBefore;
    if (failures > 0 || wasStopped) {
      this.#screen.pane.tell((text) =>
        [wasStopped ? whatIsLeft(text) : "", whatFailed(text, kind, outcome)].join(" ").trim(),
      );
    }
    const isThere = list.chosenAt <= startedAt && this.#lists().includes(list);
    if (isNaming && failures > 0 && isThere) {
      list.changeNaming({ state: "refused" });
      return;
    }

    await Promise.all(
      this.#lists().map(async (shown) => {
        await shown.checkAgain();
        // Results are in many folders, so only a file that was there already belongs to them
        const isHere = !isSearch(shown.view.source) || action.do === "rename";
        const isSelected = isHere && (await shown.selectNew(made, startedAt));
        const isNew = action.do === "new_folder" || action.do === "new_file";
        if (isSelected && isNew && shown === list) list.startNaming();
      }),
    );
    // Until now the new name was only shown, and from here on it is the one on the disk
    if (isNaming && list.view.naming?.path === naming.path) list.stopNaming();
  }
}
