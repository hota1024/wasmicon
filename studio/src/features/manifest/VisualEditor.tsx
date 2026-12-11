// The visual view of wasmicon.toml: requirements, default board, wiring, buses, runtime and the pin diagram.

import { Switch } from "@base-ui/react/switch";
import { AlertCircle, AlertTriangle, Info, X } from "lucide-react";
import { type FormEvent, type ReactNode, useState } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { boardLabel, profiles } from "../../core/boards";
import { Badge, Button, Select, type SelectOption, inputClass } from "../../ui/primitives";
import { type Analysis, BUSES, type BusName, type Issue, type ManifestModel, type PinUse, routablePins, validRoleName } from "./model";
import { addRequiredRole, removeRequiredRole, setBus, setDefaultBoard, setJit, setRole } from "./ops";
import { PinDiagram, ROLE_DRAG_TYPE, usePinUseLabel } from "./PinDiagram";
import type { ManifestDoc } from "./useManifest";
import s from "./manifest.module.css";

type Apply = ManifestDoc["apply"];

const UNSET = "__unset";
const NONE = "none";

export function VisualEditor({ doc, onOpenText }: { doc: ManifestDoc; onOpenText: () => void }) {
  const { t } = useTranslation();
  const { model, analysis, apply } = doc;

  if (doc.parseError !== null) {
    return (
      <div className={s.visual}>
        <div className={s.banner} role="alert">
          <AlertCircle size={16} />
          <div className={s.bannerText}>
            <span className={s.bannerTitle}>{t("manifest:parseError.title")}</span>
            <span>{t("manifest:parseError.body")}</span>
            <span className={s.mono}>{doc.parseError}</span>
          </div>
          <Button onClick={onOpenText}>{t("manifest:parseError.openText")}</Button>
        </div>
      </div>
    );
  }
  if (!model) return null;

  return (
    <div className={s.visual}>
      {doc.editError !== null && (
        <div className={s.banner} data-tone="warning" role="alert">
          <AlertTriangle size={16} />
          <span className={s.bannerText}>{t("manifest:editFailed", { reason: doc.editError })}</span>
          <Button variant="ghost" onClick={doc.clearEditError}>
            {t("manifest:dismiss")}
          </Button>
        </div>
      )}
      {!analysis && (
        <div className={s.banner} data-tone="warning">
          <AlertTriangle size={16} />
          <span className={s.bannerText}>{t("manifest:unknownBoard", { board: doc.board })}</span>
        </div>
      )}
      <Requirements model={model} analysis={analysis} apply={apply} />
      <DefaultBoard model={model} apply={apply} />
      {analysis && <Wiring analysis={analysis} apply={apply} />}
      {analysis && (
        <Section title={t("manifest:section.pins")}>
          <PinDiagram analysis={analysis} apply={apply} />
        </Section>
      )}
      {analysis && <Buses analysis={analysis} apply={apply} />}
      <Runtime model={model} apply={apply} />
      <ReadOnly model={model} />
      {analysis && <Issues issues={analysis.issues} />}
    </div>
  );
}

function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className={s.section}>
      <header className={s.sectionHeader}>
        <h2 className={s.sectionTitle}>{title}</h2>
        {hint && <span className={s.hint}>{hint}</span>}
      </header>
      {children}
    </section>
  );
}

function Requirements({ model, analysis, apply }: { model: ManifestModel; analysis: Analysis | null; apply: Apply }) {
  const { t } = useTranslation();
  const [name, setName] = useState("");
  const valid = validRoleName(name);
  const dup = model.pinRoles.includes(name);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (valid && !dup && apply((x) => addRequiredRole(x, name))) setName("");
  };
  const remove = (role: string) => apply((x) => removeRequiredRole(x, role));

  return (
    <Section title={t("manifest:section.requirements")} hint={t("manifest:section.requirementsHint")}>
      {model.pinRoles.length === 0 ? (
        <span className={s.muted}>{t("manifest:requirements.empty")}</span>
      ) : (
        <div className={s.chips}>
          {model.pinRoles.map((role) => (
            <span
              key={role}
              className={s.chip}
              draggable={analysis !== null}
              onDragStart={(e) => {
                e.dataTransfer.setData(ROLE_DRAG_TYPE, role);
                e.dataTransfer.effectAllowed = "link";
              }}
            >
              {role}
              <button
                type="button"
                className={s.chipRemove}
                aria-label={t("manifest:requirements.remove", { role })}
                onClick={() => remove(role)}
              >
                <X size={12} />
              </button>
            </span>
          ))}
        </div>
      )}
      <form className={s.row} onSubmit={submit}>
        <input
          className={inputClass}
          value={name}
          placeholder={t("manifest:requirements.newRole")}
          aria-label={t("manifest:requirements.newRole")}
          onChange={(e) => setName(e.target.value)}
        />
        <Button type="submit" disabled={!valid || dup}>
          {t("manifest:requirements.add")}
        </Button>
        {name !== "" && !valid && <span className={s.error}>{t("manifest:requirements.invalidName")}</span>}
        {dup && <span className={s.error}>{t("manifest:requirements.duplicate", { role: name })}</span>}
      </form>
    </Section>
  );
}

function DefaultBoard({ model, apply }: { model: ManifestModel; apply: Apply }) {
  const { t } = useTranslation();
  const options: SelectOption[] = [
    { value: UNSET, label: t("manifest:defaults.none") },
    ...profiles.map((p) => ({ value: p.name, label: boardLabel(p.name), hint: p.name })),
  ];
  if (model.defaultBoard !== null && !profiles.some((p) => p.name === model.defaultBoard)) {
    options.push({ value: model.defaultBoard, label: model.defaultBoard });
  }
  return (
    <Section title={t("manifest:section.defaults")} hint={t("manifest:section.defaultsHint")}>
      <div className={s.row}>
        <Select
          ariaLabel={t("manifest:section.defaults")}
          value={model.defaultBoard ?? UNSET}
          options={options}
          onChange={(v) => apply((x) => setDefaultBoard(x, v === UNSET ? null : v))}
        />
      </div>
    </Section>
  );
}

/** Select options for a role: not in the table, "none", then every GPIO with what uses it. */
function pinOptions(analysis: Analysis, t: TFunction, label: (u: PinUse) => string): SelectOption[] {
  return [
    { value: UNSET, label: t("manifest:wiring.unassigned") },
    { value: NONE, label: t("manifest:wiring.none") },
    ...analysis.pins.map((c) => ({
      value: String(c.gpio),
      label: t("manifest:wiring.gpio", { gpio: c.gpio }),
      hint: c.reserved ? t("manifest:pin.reserved") : c.uses.map(label).join(", ") || undefined,
    })),
  ];
}

function Wiring({ analysis, apply }: { analysis: Analysis; apply: Apply }) {
  const { t } = useTranslation();
  const { wiring, tables, roles } = analysis;
  const options = pinOptions(analysis, t, usePinUseLabel());
  return (
    <Section
      title={t("manifest:section.wiring")}
      hint={t("manifest:section.wiringHint", { board: boardLabel(analysis.profile.name), wiring })}
    >
      {roles.length === 0 ? (
        <span className={s.muted}>{t("manifest:wiring.empty")}</span>
      ) : (
        <div className={s.table}>
          <span className={s.tableHead}>{t("manifest:wiring.role")}</span>
          <span className={s.tableHead}>{t("manifest:wiring.pin")}</span>
          {roles.map((role) => {
            const v = tables.roles[role];
            const value = !v ? UNSET : v.kind === "none" ? NONE : v.kind === "pin" ? String(v.pin) : UNSET;
            const issues = analysis.issues.filter((i) => i.role === role && i.code !== "missingRole");
            const opts = v?.kind === "pin" && v.pin >= analysis.profile.gpioCount ? [...options, { value, label: t("manifest:wiring.gpio", { gpio: v.pin }) }] : options;
            return (
              <RoleRow key={role} role={role} undeclared={!analysis.issues.every((i) => !(i.code === "undeclaredRole" && i.role === role))}>
                <Select
                  ariaLabel={t("manifest:wiring.selectLabel", { role })}
                  value={value}
                  options={opts}
                  onChange={(next) =>
                    apply((x) => setRole(x, wiring, role, next === UNSET ? null : next === NONE ? "none" : Number(next)))
                  }
                />
                {issues.length > 0 && (
                  <div className={s.cellIssues}>
                    {issues.map((i, n) => (
                      <IssueLine key={n} issue={i} />
                    ))}
                  </div>
                )}
              </RoleRow>
            );
          })}
        </div>
      )}
    </Section>
  );
}

function RoleRow({ role, undeclared, children }: { role: string; undeclared: boolean; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <>
      <span className={s.roleName}>
        {role}
        {undeclared && <Badge tone="warning">{t("manifest:wiring.undeclared")}</Badge>}
      </span>
      {children}
    </>
  );
}

function Buses({ analysis, apply }: { analysis: Analysis; apply: Apply }) {
  const { t } = useTranslation();
  return (
    <Section title={t("manifest:section.buses")} hint={t("manifest:section.busesHint")}>
      {(["spi", "i2c", "uart"] as const).map((bus) => (
        <BusRow key={bus} bus={bus} analysis={analysis} apply={apply} />
      ))}
    </Section>
  );
}

function BusRow({ bus, analysis, apply }: { bus: BusName; analysis: Analysis; apply: Apply }) {
  const { t } = useTranslation();
  const { profile, wiring, buses } = analysis;
  const label = usePinUseLabel();
  const signals = BUSES[bus].signals;
  const [draft, setDraft] = useState<Record<string, number>>({});
  const board = boardLabel(profile.name);
  const title = t(`manifest:bus.${bus}`);
  const written = bus === "uart" ? buses.uart1 : bus === "spi" ? (buses.moved.spi ? buses.spi0 : null) : buses.moved.i2c ? buses.i2c0 : null;
  const defaults = bus === "spi" ? profile.buses.spi0 : bus === "i2c" ? profile.buses.i2c0 : null;
  const current = (written ?? defaults) as Record<string, number> | null;

  const head = (badge?: ReactNode) => (
    <div className={s.busHead}>
      {title}
      {badge}
    </div>
  );
  if (profile.pinMux === "fixed") {
    return (
      <div className={s.bus}>
        {head(defaults ? <Badge>{t("manifest:bus.default")}</Badge> : undefined)}
        {defaults && <Pins pins={defaults as Record<string, number>} />}
        <span className={s.muted}>{t(bus === "uart" ? "manifest:bus.noUart" : "manifest:bus.fixed", { board })}</span>
      </div>
    );
  }
  if (bus !== "uart" && !defaults) {
    return (
      <div className={s.bus}>
        {head()}
        <span className={s.muted}>{t("manifest:bus.noBus", { board, bus: title })}</span>
      </div>
    );
  }

  const options = (signal: (typeof signals)[number]): SelectOption[] =>
    routablePins(profile, signal).map((p) => {
      const cell = analysis.pins[p];
      return { value: String(p), label: t("manifest:wiring.gpio", { gpio: p }), hint: cell?.uses.map(label).join(", ") || undefined };
    });
  const write = (pins: Record<string, number> | null) => apply((x) => setBus(x, wiring, bus, pins));

  if (!written && bus === "uart") {
    const complete = signals.every((sg) => draft[sg] !== undefined);
    return (
      <div className={s.bus}>
        {head()}
        <span className={s.muted}>{t("manifest:bus.uartNone")}</span>
        <div className={s.row}>
          {signals.map((sg) => (
            <span key={sg} className={s.signal}>
              {sg}
              <Select
                ariaLabel={t("manifest:bus.signalLabel", { bus: title, signal: sg })}
                value={draft[sg] === undefined ? UNSET : String(draft[sg])}
                options={[{ value: UNSET, label: t("manifest:bus.pick") }, ...options(sg)]}
                onChange={(v) =>
                  setDraft((d) => {
                    const { [sg]: _, ...rest } = d;
                    return v === UNSET ? rest : { ...rest, [sg]: Number(v) };
                  })
                }
              />
            </span>
          ))}
          <Button disabled={!complete} onClick={() => write(draft) && setDraft({})}>
            {t("manifest:bus.addUart")}
          </Button>
        </div>
      </div>
    );
  }

  return (
    <div className={s.bus}>
      {head(<Badge tone={written ? "success" : undefined}>{t(written ? "manifest:bus.moved" : "manifest:bus.default")}</Badge>)}
      {written ? (
        <div className={s.row}>
          {signals.map((sg) => (
            <span key={sg} className={s.signal}>
              {sg}
              <Select
                ariaLabel={t("manifest:bus.signalLabel", { bus: title, signal: sg })}
                value={String(written[sg as keyof typeof written])}
                options={options(sg)}
                onChange={(v) => write({ ...(written as Record<string, number>), [sg]: Number(v) })}
              />
            </span>
          ))}
          <Button variant="ghost" onClick={() => write(null)}>
            {t(bus === "uart" ? "manifest:bus.removeUart" : "manifest:bus.reset")}
          </Button>
        </div>
      ) : (
        <div className={s.row}>
          {current && <Pins pins={current} />}
          <Button onClick={() => current && write(current)}>{t("manifest:bus.move")}</Button>
        </div>
      )}
    </div>
  );
}

function Pins({ pins }: { pins: Record<string, number> }) {
  return (
    <div className={s.row}>
      {Object.entries(pins).map(([k, v]) => (
        <span key={k} className={s.signal}>
          {k} = {v}
        </span>
      ))}
    </div>
  );
}

function Runtime({ model, apply }: { model: ManifestModel; apply: Apply }) {
  const { t } = useTranslation();
  return (
    <Section title={t("manifest:section.runtime")}>
      <label className={s.row}>
        <Switch.Root className={s.switch} checked={model.jit} onCheckedChange={(on) => apply((x) => setJit(x, on))}>
          <Switch.Thumb className={s.thumb} />
        </Switch.Root>
        {t("manifest:runtime.jit")}
      </label>
      <span className={s.hint}>{t("manifest:runtime.jitHint")}</span>
    </Section>
  );
}

function ReadOnly({ model }: { model: ManifestModel }) {
  const { t } = useTranslation();
  return (
    <>
      <Section title={t("manifest:section.assets")} hint={t("manifest:assets.readOnly")}>
        {model.assets.length === 0 ? (
          <span className={s.muted}>{t("manifest:assets.empty")}</span>
        ) : (
          <ul className={s.list}>
            {model.assets.map(([name, file]) => (
              <li key={name} className={s.listRow}>
                <span className={s.sideRole}>{name}</span>
                <span className={s.sidePin}>{file}</span>
              </li>
            ))}
          </ul>
        )}
      </Section>
      <Section title={t("manifest:section.replay")}>
        <ul className={s.list}>
          <li>{t("manifest:replay.i2c", { file: model.i2cReplay ?? t("manifest:replay.none") })}</li>
          <li>{t("manifest:replay.uart", { file: model.uartReplay ?? t("manifest:replay.none") })}</li>
        </ul>
      </Section>
      <Section title={t("manifest:section.firmware")}>
        {model.firmware ? (
          <div className={s.row}>
            {model.firmware.version !== null && <span>{t("manifest:firmware.version", { version: model.firmware.version })}</span>}
            {model.firmware.variant !== null && <span>{t("manifest:firmware.variant", { variant: model.firmware.variant })}</span>}
          </div>
        ) : (
          <span className={s.muted}>{t("manifest:firmware.none")}</span>
        )}
      </Section>
    </>
  );
}

const SEVERITY_ICON = { error: AlertCircle, warning: AlertTriangle, info: Info } as const;

export function IssueLine({ issue }: { issue: Issue }) {
  const { t } = useTranslation();
  const Icon = SEVERITY_ICON[issue.severity];
  return (
    <div className={s.issue} data-severity={issue.severity}>
      <Icon size={14} aria-label={t(`manifest:severity.${issue.severity}`)} />
      <span>{t(`manifest:issue.${issue.code}`, issue.params)}</span>
    </div>
  );
}

function Issues({ issues }: { issues: Issue[] }) {
  const { t } = useTranslation();
  return (
    <Section title={t("manifest:section.issues")} hint={t("manifest:advisory")}>
      {issues.length === 0 ? (
        <span className={s.muted}>{t("manifest:noIssues")}</span>
      ) : (
        issues.map((i, n) => <IssueLine key={n} issue={i} />)
      )}
    </Section>
  );
}
