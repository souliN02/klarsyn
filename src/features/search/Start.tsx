import { useLanguage } from "../../lib/language";

/** What there is to see before anything is typed: how to search. */
export function Start() {
  const { text } = useLanguage();
  return (
    <div className="grid flex-1 place-content-center gap-4 p-6">
      <h1 className="font-semibold">{text.start}</h1>
      <dl className="grid grid-cols-[auto_auto] items-center gap-x-4 gap-y-2.5 text-second">
        {text.examples.map(([typed, finds]) => (
          <div key={typed} className="contents">
            <dt className="justify-self-start rounded-row border border-edge px-2 py-0.5">
              {typed}
            </dt>
            <dd className="text-ink-2">{finds}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}
