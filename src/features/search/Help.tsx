import { useLanguage } from "../../lib/language";

/** How to search, with an example for everything that can be typed. */
export function Help() {
  const { text } = useLanguage();
  return (
    <div className="grid gap-4 p-2">
      <h2 className="font-semibold">{text.start}</h2>
      <dl className="grid grid-cols-[auto_auto] items-center gap-x-4 gap-y-2.5 text-second">
        {text.examples.map(([typed, finds]) => (
          <div key={typed} className="contents">
            <dt className="justify-self-start rounded-row border border-edge px-2 py-0.5">
              {typed}
            </dt>
            <dd>{finds}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}
