import { en, type Key } from "./i18n/en.ts";
import { it } from "./i18n/it.ts";

export type { Key };
export type Language = "en" | "it";
export type Values = Record<string, string | number>;

const texts: Record<Language, Record<Key, string>> = { en, it };

export function pickLanguage(preferred: readonly string[]): Language {
  for (const tag of preferred) {
    const language = tag.toLowerCase().split("-")[0];
    if (language === "en" || language === "it") return language;
  }
  return "en";
}

export const language = pickLanguage(globalThis.navigator?.languages ?? []);

export function format(text: string, values: Values): string {
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => String(values[name] ?? whole));
}

export function t(key: Key, values: Values = {}): string {
  return format(texts[language][key], values);
}

/** "1 server", "2 servers". Both languages have only these two forms. */
export function counted(what: "server" | "package" | "guest" | "alarm" | "chosen", count: number): string {
  return t(`count.${what}.${count === 1 ? "one" : "other"}`, { count });
}

export function isKey(key: string): key is Key {
  return Object.hasOwn(en, key);
}

export function duration(seconds: number, lang: Language = language): string {
  const units = [["day", 86_400], ["hour", 3600], ["minute", 60]] as const;
  for (const [unit, size] of units) {
    if (seconds >= size) {
      const options = { style: "unit", unit, unitDisplay: "long" } as const;
      return new Intl.NumberFormat(lang, options).format(Math.floor(seconds / size));
    }
  }
  return texts[lang]["duration.short"];
}

/** The time, with the date when it is not today and the year when it is not this one. */
export function moment(unixSeconds: number, lang: Language = language, now = new Date()): string {
  const date = new Date(unixSeconds * 1000);
  const time = { hour: "2-digit", minute: "2-digit" } as const;
  const sameDay = date.toDateString() === now.toDateString();
  const year = date.getFullYear() === now.getFullYear() ? undefined : "numeric";
  const options = sameDay ? time : ({ day: "numeric", month: "short", year, ...time } as const);
  return new Intl.DateTimeFormat(lang, options).format(date);
}

const named = (options: Intl.DateTimeFormatOptions) => (unixSeconds: number, lang: Language = language) =>
  new Intl.DateTimeFormat(lang, options).format(new Date(unixSeconds * 1000));
/** Short names for the marks of a chart. */
export const timeName = named({ hour: "2-digit", minute: "2-digit" });
export const dayName = named({ day: "numeric", month: "short" });
export const monthName = named({ month: "short" });

const UNITS = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];

/** Sizes in the units that Proxmox shows. */
export function bytes(value: number, lang: Language = language): string {
  let unit = 0;
  while (Math.round(value * 10) / 10 >= 1023.5 && unit < UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  const maximumFractionDigits = value < 10 ? 1 : 0;
  return `${new Intl.NumberFormat(lang, { maximumFractionDigits }).format(value)} ${UNITS[unit]}`;
}

export function percent(share: number, lang: Language = language): string {
  return new Intl.NumberFormat(lang, { style: "percent", maximumFractionDigits: 0 }).format(share);
}
