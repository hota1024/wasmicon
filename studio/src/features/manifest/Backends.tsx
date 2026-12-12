// The display and touch entries of one board ([board.<wiring>.display] / .touch): driver, pins, rotation, scale, calibration.
//
// A new entry or a driver switch that needs pins the table lacks is held as
// a draft until every required key has a value, then written at once: the CLI
// refuses an entry with some of its driver's keys, as it refuses a bus table
// with some of its pins.

import { useState } from "react";
import { useTranslation } from "react-i18next";
import { boardLabel } from "../../core/boards";
import { Button, Select, type SelectOption } from "../../ui/primitives";
import { FieldRow, NumberInput } from "./fields";
import {
  type Analysis,
  BACKEND_PIN_KEYS,
  BACKENDS,
  type BackendKind,
  MAX_SCALE,
  MAX_SPI,
  ROTATIONS,
  TOUCH_OVER,
  XPT2046_RAW_MAX,
  driverKeys,
  roleValue,
} from "./model";
import { removeBackend, setBackendKey, writeBackend } from "./ops";
import { usePinUseLabel } from "./PinDiagram";
import s from "./manifest.module.css";

type Apply = (edit: (text: string) => string) => boolean;

const NONE = "__none";
const UNSET = "__unset";

/** A key's value when it is a non-negative integer, else null. */
function uintOf(v: unknown): number | null {
  const r = roleValue(v);
  return r.kind === "pin" ? r.pin : null;
}

interface Draft {
  driver: string;
  values: Record<string, number>;
}

/** Number keys offered as a choice: their legal values, from manifest.rs and the port's constants. */
const CHOICES: Record<string, readonly number[]> = {
  rotation: ROTATIONS,
  scale: Array.from({ length: MAX_SCALE }, (_, i) => i + 1),
  spi: Array.from({ length: MAX_SPI }, (_, i) => i),
};

export function BackendEditor({ kind, analysis, apply }: { kind: BackendKind; analysis: Analysis; apply: Apply }) {
  const { t } = useTranslation();
  const { profile, wiring, tables } = analysis;
  const pinLabel = usePinUseLabel();
  const [draft, setDraft] = useState<Draft | null>(null);
  const table = tables[kind];
  const written = table && typeof table.driver === "string" ? table.driver : null;
  const has = kind === "display" ? profile.displayDrivers : profile.touchDrivers;
  const board = boardLabel(profile.name);
  const issuesOf = (field: string) => analysis.issues.filter((i) => i.field === `${kind}.${field}`);

  if (has.length === 0 && !table) {
    return (
      <div className={s.bus}>
        <div className={s.busHead}>{t(`manifest:backend.${kind}`)}</div>
        <span className={s.muted}>{t(`manifest:backend.noDrivers.${kind}`, { board })}</span>
      </div>
    );
  }

  const driverOptions: SelectOption[] = [
    { value: NONE, label: t("manifest:backend.noEntry") },
    ...has.map((d) => ({ value: d, label: d, hint: kind === "touch" ? t("manifest:backend.over", { display: TOUCH_OVER[d] ?? "" }) : undefined })),
  ];
  if (written !== null && !has.includes(written)) driverOptions.push({ value: written, label: written, hint: t("manifest:backend.notInFirmware") });
  if (table && written === null) driverOptions.push({ value: UNSET, label: t("manifest:backend.noDriver") });

  const valuesOf = (driver: string): Record<string, number> => {
    const out: Record<string, number> = {};
    if (!table) return out;
    for (const k of driverKeys(kind, driver)) {
      const v = uintOf(table[k]);
      if (v !== null) out[k] = v;
    }
    return out;
  };
  const chooseDriver = (d: string) => {
    if (d === UNSET) return;
    if (d === NONE) {
      setDraft(null);
      if (table) apply((x) => removeBackend(x, wiring, kind));
      return;
    }
    const values = valuesOf(d);
    const spec = BACKENDS[kind][d];
    const complete = !spec || spec.required.every((k) => values[k] !== undefined);
    if (complete) {
      setDraft(null);
      apply((x) => writeBackend(x, wiring, kind, d, {}));
    } else setDraft({ driver: d, values });
  };

  const pinOptions = (optional: boolean): SelectOption[] => [
    ...(optional ? [{ value: UNSET, label: t("manifest:backend.notSet") }] : []),
    ...analysis.pins.map((c) => ({
      value: String(c.gpio),
      label: t("manifest:wiring.gpio", { gpio: c.gpio }),
      hint: c.reserved ? t("manifest:pin.reserved") : c.uses.map(pinLabel).join(", ") || undefined,
    })),
  ];

  /** One key's control; `set` writes it (null removes it). */
  const control = (key: string, value: number | null, required: boolean, set: (v: number | null) => void) => {
    const label = t("manifest:backend.keyLabel", { kind: t(`manifest:backend.${kind}`), key });
    if (BACKEND_PIN_KEYS.includes(key)) {
      const opts = pinOptions(!required);
      if (value !== null && !opts.some((o) => o.value === String(value))) opts.push({ value: String(value), label: t("manifest:wiring.gpio", { gpio: value }) });
      if (value === null && required) opts.unshift({ value: UNSET, label: t("manifest:bus.pick") });
      return <Select ariaLabel={label} value={value === null ? UNSET : String(value)} options={opts} onChange={(v) => set(v === UNSET ? null : Number(v))} />;
    }
    const choices = CHOICES[key];
    if (choices) {
      const opts: SelectOption[] = [{ value: UNSET, label: t(`manifest:backend.default.${key}`) }, ...choices.map((n) => ({ value: String(n), label: String(n) }))];
      if (value !== null && !choices.includes(value)) opts.push({ value: String(value), label: String(value) });
      return <Select ariaLabel={label} value={value === null ? UNSET : String(value)} options={opts} onChange={(v) => set(v === UNSET ? null : Number(v))} />;
    }
    return <NumberInput ariaLabel={label} value={value} max={XPT2046_RAW_MAX} onCommit={set} />;
  };

  const driver = draft?.driver ?? written;
  const spec = driver === null ? undefined : BACKENDS[kind][driver];

  return (
    <div className={s.bus}>
      <div className={s.busHead}>{t(`manifest:backend.${kind}`)}</div>
      <div className={s.form}>
        <FieldRow label={t("manifest:backend.driver")} issues={draft ? [] : issuesOf("driver")}>
          <Select ariaLabel={t("manifest:backend.driverLabel", { kind: t(`manifest:backend.${kind}`) })} value={draft?.driver ?? written ?? (table ? UNSET : NONE)} options={driverOptions} onChange={chooseDriver} />
        </FieldRow>
        {draft && spec && (
          <>
            {driverKeys(kind, draft.driver)
              .filter((k) => spec.required.includes(k) || BACKEND_PIN_KEYS.includes(k))
              .map((k) => (
                <FieldRow key={k} label={<span className={s.mono}>{k}</span>}>
                  {control(k, draft.values[k] ?? null, spec.required.includes(k), (v) =>
                    setDraft((d) => {
                      if (!d) return d;
                      const { [k]: _, ...rest } = d.values;
                      return { ...d, values: v === null ? rest : { ...rest, [k]: v } };
                    }),
                  )}
                </FieldRow>
              ))}
          </>
        )}
        {!draft &&
          table &&
          spec &&
          driverKeys(kind, written!).map((k) => (
            <FieldRow key={k} label={<span className={s.mono}>{k}</span>} issues={issuesOf(k)}>
              {control(k, uintOf(table[k]), spec.required.includes(k), (v) =>
                apply((x) => setBackendKey(x, wiring, kind, k, v)),
              )}
            </FieldRow>
          ))}
        {!draft &&
          table &&
          Object.keys(table)
            .filter((k) => k !== "driver" && !(spec && driverKeys(kind, written!).includes(k)))
            .map((k) => (
              <FieldRow key={k} label={<span className={s.mono}>{k}</span>} issues={issuesOf(k)}>
                <span className={s.mono}>{String(table[k])}</span>
                <Button variant="ghost" onClick={() => apply((x) => setBackendKey(x, wiring, kind, k, null))}>
                  {t("manifest:backend.removeKey")}
                </Button>
              </FieldRow>
            ))}
      </div>
      {draft && spec && (
        <div className={s.row}>
          <span className={s.hint}>{t("manifest:backend.draftHint", { keys: spec.required.join(", ") })}</span>
          <Button
            disabled={!spec.required.every((k) => draft.values[k] !== undefined)}
            onClick={() => apply((x) => writeBackend(x, wiring, kind, draft.driver, draft.values)) && setDraft(null)}
          >
            {t("manifest:backend.write")}
          </Button>
          <Button variant="ghost" onClick={() => setDraft(null)}>
            {t("manifest:backend.cancel")}
          </Button>
        </div>
      )}
      {!draft && written === "tab5" && <span className={s.hint}>{t(`manifest:backend.tab5.${kind}`)}</span>}
      {kind === "display" && table && tables.touch && <span className={s.hint}>{t("manifest:backend.removesTouch")}</span>}
      {!draft && kind === "touch" && table === null && has.length > 0 && <span className={s.hint}>{t("manifest:backend.touchHint", { pairs: has.map((d) => `${d} / ${TOUCH_OVER[d]}`).join(", ") })}</span>}
    </div>
  );
}
