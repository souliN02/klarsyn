import { GearSixIcon } from "@phosphor-icons/react";
import { useLanguage } from "../lib/language";
import type { Language } from "../lib/rust/Language";
import { BarButton } from "./TitleBar";

/** Every language is called what it calls itself, so anybody can find their own. */
const LANGUAGES: [Language, string][] = [
  ["en", "English"],
  ["da", "Dansk"],
];

export function SettingsMenu({ onLanguage }: { onLanguage: (language: Language) => void }) {
  const { language, text } = useLanguage();
  return (
    <>
      <BarButton label={text.settings} popoverTarget="settings">
        <GearSixIcon size={18} />
      </BarButton>
      <div
        id="settings"
        popover="auto"
        className="glass glass-over-content fixed inset-auto top-14 right-34 w-52 rounded-control p-2 text-ink opacity-0 transition-opacity duration-150 open:opacity-100 motion-reduce:transition-none starting:open:opacity-0"
      >
        <fieldset>
          <legend className="px-2 pt-1 pb-1.5 font-semibold text-second">{text.language}</legend>
          {LANGUAGES.map(([code, name]) => (
            <label
              key={code}
              className="flex h-8.5 items-center gap-2.5 rounded-row px-2 hover:bg-row-hover has-checked:bg-row-on"
            >
              <input
                type="radio"
                name="language"
                checked={code === language}
                onChange={() => onLanguage(code)}
              />
              {name}
            </label>
          ))}
        </fieldset>
      </div>
    </>
  );
}
