import { createContext, type ReactNode, useContext, useEffect, useMemo } from "react";
import { da } from "../locales/da";
import { en, type Text } from "../locales/en";
import type { Language } from "./rust/Language";

const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** The texts of one language, and how it writes numbers and dates. */
export function speak(language: Language, now = () => new Date()) {
  const text: Text = language === "da" ? da : en;
  const locale = language === "da" ? "da-DK" : "en-GB";
  const whole = new Intl.NumberFormat(locale, { maximumFractionDigits: 0 });
  const tenths = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 });
  const time = new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" });
  const day = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" });
  const dayAndYear = new Intl.DateTimeFormat(locale, { dateStyle: "medium" });
  const exact = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });

  return {
    language,
    text,
    number: (value: number) => whole.format(value),
    size(bytes: number) {
      let size = bytes;
      let unit = 0;
      // From 1000 and not 1024, so there are never more than three digits
      while (size >= 1000 && unit < UNITS.length - 1) {
        size /= 1024;
        unit += 1;
      }
      return `${(size < 10 && unit > 1 ? tenths : whole).format(size)} ${UNITS[unit]}`;
    },
    /** The time for today, the day for this year, and the year for everything else. */
    date(seconds: number) {
      if (seconds === 0) return "";
      const date = new Date(seconds * 1000);
      const today = now();
      if (date.toDateString() === today.toDateString()) return time.format(date);
      if (date.getFullYear() === today.getFullYear()) return day.format(date);
      return dayAndYear.format(date);
    },
    /** With day and time, for whoever compares two files. */
    moment: (seconds: number) => (seconds === 0 ? "" : exact.format(new Date(seconds * 1000))),
  };
}

export type Speech = ReturnType<typeof speak>;

const Speaking = createContext<Speech>(speak("en"));

export const useLanguage = () => useContext(Speaking);

export function LanguageProvider({
  language,
  children,
}: {
  language: Language;
  children: ReactNode;
}) {
  const speech = useMemo(() => speak(language), [language]);
  useEffect(() => {
    document.documentElement.lang = language;
  }, [language]);
  return <Speaking value={speech}>{children}</Speaking>;
}
