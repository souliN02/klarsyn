import { WarningIcon } from "@phosphor-icons/react";
import { type MouseEvent, type ReactNode, type Ref, useEffect, useRef, useState } from "react";
import { FileIcon } from "../../components/FileIcon";
import { useLanguage } from "../../lib/language";
import type { Answer } from "../../lib/rust/Answer";
import type { Item } from "../../lib/rust/Item";
import type { Question } from "../../lib/rust/Question";
import { useView } from "../../lib/store";
import type { Actions } from "./actions";

type QuestionDialogProps = {
  actions: Actions;
  /** The keys need another place. */
  onDone: () => void;
};

/** The question that a job waits for. */
export function QuestionDialog({ actions, onDone }: QuestionDialogProps) {
  const { asked } = useView(actions);
  const isAsked = asked !== null;
  useEffect(() => (isAsked ? onDone : undefined), [isAsked, onDone]);
  if (!asked) return null;
  const { job, question } = asked;
  return (
    <Dialog
      // The next question of the same kind stays in this dialog, so nothing flickers. With another
      // reason to delete for good, the way out gets the focus again
      key={`${job} ${question.about} ${"why" in question ? question.why : ""}`}
      question={question}
      onAnswer={(answer, forAll) => actions.answer(job, answer, forAll)}
      onStop={() => actions.stop(job)}
    />
  );
}

type DialogProps = {
  question: Question;
  onAnswer: (answer: Answer, forAll?: boolean) => void;
  onStop: () => void;
};

function Dialog({ question, onAnswer, onStop }: DialogProps) {
  const { text } = useLanguage();
  const dialog = useRef<HTMLDialogElement>(null);
  const safest = useRef<HTMLButtonElement>(null);
  // Enter must never lose a file, and the browser would choose the first button
  useEffect(() => {
    dialog.current?.showModal();
    safest.current?.focus();
  }, []);
  // The button that had the focus can be gone with the last question
  useEffect(() => {
    if (!document.activeElement?.closest("dialog button, dialog input")) safest.current?.focus();
  }, [question]);
  const cancel = <Button onClick={() => dialog.current?.close()}>{text.cancel}</Button>;
  return (
    <dialog
      ref={dialog}
      aria-labelledby="question"
      onClose={onStop}
      onKeyDown={(event) => {
        event.stopPropagation();
        // Held down, it would also answer the next question, which nobody has read
        if (event.key === "Enter" && event.repeat) event.preventDefault();
      }}
      className="glass glass-over-content m-auto w-130 select-none max-w-[calc(100vw-32px)] rounded-pane p-5 text-ink opacity-0 transition-opacity duration-150 backdrop:bg-body-tint open:opacity-100 motion-reduce:transition-none starting:open:opacity-0"
    >
      {question.about === "same_name" ? (
        <SameName question={question} safest={safest} cancel={cancel} onAnswer={onAnswer} />
      ) : (
        <Danger question={question} onGoOn={() => onAnswer("go_on")}>
          <Button ref={safest} onClick={() => dialog.current?.close()}>
            {text.cancel}
          </Button>
        </Danger>
      )}
    </dialog>
  );
}

type SameNameProps = {
  question: Extract<Question, { about: "same_name" }>;
  safest: Ref<HTMLButtonElement>;
  cancel: ReactNode;
  onAnswer: DialogProps["onAnswer"];
};

function SameName({ question, safest, cancel, onAnswer }: SameNameProps) {
  const { text, number } = useLanguage();
  const [forAll, setForAll] = useState(false);
  const { others, can_replace } = question;
  return (
    <>
      <h2 id="question" className="font-semibold wrap-anywhere">
        {text.sameName(question.old.name)}
      </h2>
      <div className="mt-4 grid grid-cols-2 gap-3">
        <FileCard title={text.newOne} item={question.new} other={question.old} />
        <FileCard title={text.oldOne} item={question.old} other={question.new} />
      </div>
      {!can_replace && <p className="mt-3">{text.cannotReplace}</p>}
      {others > 0 && (
        <label className="mt-3 -mb-1 flex h-8 w-fit items-center gap-2.5">
          <input
            type="checkbox"
            checked={forAll}
            onChange={(event) => setForAll(event.target.checked)}
          />
          {text.forAll(others, number(others))}
        </label>
      )}
      <div className="mt-5 flex flex-wrap justify-end gap-2">
        {can_replace && <Button onClick={() => onAnswer("replace", forAll)}>{text.replace}</Button>}
        <Button ref={safest} onClick={() => onAnswer("keep_both", forAll)}>
          {text.keepBoth}
        </Button>
        <Button onClick={() => onAnswer("skip", forAll)}>{text.skip}</Button>
        {cancel}
      </div>
    </>
  );
}

/** What there is to know about one of two files with the same name. */
function FileCard({ title, item, other }: { title: string; item: Item; other: Item }) {
  const { text, size, moment } = useLanguage();
  const facts = [
    { fact: moment(item.modified), isMore: item.modified > other.modified, more: text.newer },
    {
      fact: item.is_folder ? "" : size(item.size),
      isMore: !item.is_folder && !other.is_folder && item.size > other.size,
      more: text.larger,
    },
  ];
  return (
    <section className="min-w-0 rounded-header border border-edge p-3">
      <h3 className="flex items-center gap-2.5 font-semibold text-second">
        <FileIcon item={item} isStill />
        {title}
      </h3>
      <dl className="mt-2 grid gap-1 text-second tabular-nums">
        {facts.map(({ fact, isMore, more }) => (
          <div key={more} className="flex min-h-5 flex-wrap justify-between gap-x-2">
            <dd>{fact}</dd>
            {isMore && <dd className="font-semibold">{more}</dd>}
          </div>
        ))}
      </dl>
    </section>
  );
}

type DangerProps = {
  question: Exclude<Question, { about: "same_name" }>;
  onGoOn: () => void;
  /** The way out. */
  children: ReactNode;
};

/** For what can't be undone, or what can stop programs from working. */
function Danger({ question, onGoOn, children }: DangerProps) {
  const { text, number, size } = useLanguage();
  const { names } = question;
  const isForGood = question.about === "for_good";
  const files = isForGood ? question.all.files : question.files;
  const items = files === 1 && names[0] ? `"${names[0]}"` : text.items(files, number(files));
  const why = isForGood
    ? [text.noWayBack(files, size(question.all.bytes)), text.whyForGood[question.why]]
    : [text.deletesSystem(files, number(files))];
  return (
    <>
      <h2 id="question" className="flex items-start gap-2.5 font-semibold wrap-anywhere">
        <WarningIcon size={20} weight="fill" className="shrink-0 text-danger" />
        {isForGood ? text.deleteForGood(items) : text.deleteSystem}
      </h2>
      <p className="mt-3">{why.join(" ").trim()}</p>
      {(files > 1 || !isForGood) && (
        <ul className="mt-3 rounded-header border border-edge px-3 py-2 text-second">
          {names.map((name, at) => (
            // Two files in different folders can have the same name
            <li key={at} className="truncate">
              {name}
            </li>
          ))}
        </ul>
      )}
      {/* The way out is the first button for the browser too, so it always gets the focus */}
      <div className="mt-5 flex flex-row-reverse gap-2">
        {children}
        <Button isDanger onClick={onGoOn}>
          {isForGood ? text.deletePermanently : text.deleteAnyway}
        </Button>
      </div>
    </>
  );
}

type ButtonProps = {
  ref?: Ref<HTMLButtonElement>;
  isDanger?: boolean;
  onClick: () => void;
  children: ReactNode;
};

function Button({ ref, isDanger, onClick, children }: ButtonProps) {
  // The second click of a double-click would be an answer to a question that nobody has read
  const once = (event: MouseEvent) => event.detail < 2 && onClick();
  return (
    <button
      ref={ref}
      type="button"
      onClick={once}
      // Always with a frame, so everybody sees what Enter does
      className={`h-8 rounded-row px-3.5 font-medium focus:outline-2 focus:outline-accent focus:outline-offset-2 ${isDanger ? "bg-danger text-on-accent" : "bg-row-on"}`}
    >
      {children}
    </button>
  );
}
