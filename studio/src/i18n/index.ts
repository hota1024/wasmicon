// Sets up i18next with one namespace per JSON file under src/i18n/<locale>/.
//
// Each feature owns its own namespace file (src/i18n/en/<namespace>.json), so
// features never edit a shared string table. Use a key as `namespace:key`, for
// example t("project:newProject.title").

import i18n from "i18next";
import { initReactI18next } from "react-i18next";

type Bundle = Record<string, unknown>;

const files = import.meta.glob<Bundle>("./*/*.json", { eager: true, import: "default" });

/** Builds { locale: { namespace: strings } } from the globbed files. */
function resources(): Record<string, Record<string, Bundle>> {
  const out: Record<string, Record<string, Bundle>> = {};
  for (const [path, bundle] of Object.entries(files)) {
    const m = /^\.\/([^/]+)\/([^/]+)\.json$/.exec(path);
    if (!m) continue;
    const [, locale, ns] = m as unknown as [string, string, string];
    (out[locale] ??= {})[ns] = bundle;
  }
  return out;
}

const res = resources();

export const locales = Object.keys(res);
export const namespaces = Object.keys(res.en ?? {});

void i18n.use(initReactI18next).init({
  resources: res,
  lng: localStorage.getItem("studio.locale") ?? "en",
  fallbackLng: "en",
  ns: namespaces,
  defaultNS: "common",
  interpolation: { escapeValue: false },
  returnNull: false,
});

export default i18n;
