// The visual view of wasmicon.toml: requirements, default board, one card per board (pin diagram, wiring, buses, display and touch), runtime, assets, replay files and the firmware pin.

import { Switch } from "@base-ui/react/switch";
import { AlertCircle, AlertTriangle, ChevronDown, ChevronRight, Plus, Trash2, X } from "lucide-react";
import { type FormEvent, type ReactNode, useMemo, useState } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { boardLabel, profileByName, profiles, wiringBoards } from "../../core/boards";
import { Badge, Button, IconButton, Select, type SelectOption, inputClass } from "../../ui/primitives";
import { BackendEditor } from "./Backends";
import { CommitInput } from "./fields";
import { IssueLine } from "./IssueLine";
import {
  type Analysis,
  BUSES,
  type BusName,
  FIRMWARE_VARIANTS,
  MAX_ASSETS,
  type ManifestModel,
  type PinUse,
  analyze,
  fileIssues,
  routablePins,
  validAssetName,
  validFirmwareVersion,
  validRoleName,
} from "./model";
import {
  addBoard,
  addRequiredRole,
  removeBoard,
  removeRequiredRole,
  renameAsset,
  setAsset,
  setBus,
  setDefaultBoard,
  setFirmware,
  setJit,
  setReplay,
  setRole,
} from "./ops";
import { PinDiagram, ROLE_DRAG_TYPE, usePinUseLabel } from "./PinDiagram";
import { type ManifestDoc, profileForWiring } from "./useManifest";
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
      <Requirements model={model} draggable={analysis !== null || Object.keys(model.boards).length > 0} apply={apply} />
      <DefaultBoard model={model} apply={apply} />
      <Boards doc={doc} model={model} />
      <Runtime model={model} apply={apply} />
      <Assets model={model} apply={apply} />
      <Replay model={model} apply={apply} />
      <Firmware model={model} apply={apply} />
      <Issues model={model} statusBoard={doc.board} />
    </div>
  );
}

/** Each written `[board.<wiring>]` key with the profile it is checked against (null: no known board). */
function useBoardAnalyses(model: ManifestModel, statusBoard: string) {
  return useMemo(
    () =>
      Object.keys(model.boards).map((wiring) => {
        const profile = profileForWiring(wiring, statusBoard);
        return { wiring, analysis: profile ? analyze(model, profile) : null };
      }),
    [model, statusBoard],
  );
}

/**
 * One card per board the file has tables for, in file order, each with its
 * pin diagram and the tables it reads; then a control that adds a board (an
 * empty wiring table).
 */
function Boards({ doc, model }: { doc: ManifestDoc; model: ManifestModel }) {
  const { t } = useTranslation();
  const boards = useBoardAnalyses(model, doc.board);
  const written = boards.map((b) => b.wiring);
  const addable = wiringBoards.filter((p) => !written.includes(p.name));
  return (
    <section className={s.boards} aria-label={t("manifest:boards.title")}>
      <header className={s.sectionHeader}>
        <h2 className={s.sectionTitle}>{t("manifest:boards.title")}</h2>
        <span className={s.hint}>{t("manifest:boards.hint")}</span>
      </header>
      {boards.length === 0 && <span className={s.muted}>{t("manifest:boards.empty")}</span>}
      {boards.map(({ wiring, analysis }) => (
        <BoardCard key={wiring} wiring={wiring} analysis={analysis} statusBoard={doc.board} fileCount={fileIssues(model).length} apply={doc.apply} />
      ))}
      {addable.length > 0 && (
        <div className={s.addBoard}>
          <Select
            ariaLabel={t("manifest:boards.addLabel")}
            value={ADD}
            icon={<Plus size={13} />}
            options={[{ value: ADD, label: t("manifest:boards.add") }, ...addable.map((p) => ({ value: p.name, label: boardLabel(p.name), hint: p.name }))]}
            onChange={(w) => {
              if (w !== ADD) doc.apply((x) => addBoard(x, w));
            }}
          />
        </div>
      )}
    </section>
  );
}

function BoardCard({ wiring, analysis, statusBoard, fileCount, apply }: { wiring: string; analysis: Analysis | null; statusBoard: string; fileCount: number; apply: Apply }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(true);
  const current = profileByName(statusBoard)?.wiring === wiring;
  const Chevron = open ? ChevronDown : ChevronRight;
  const problems = analysis ? analysis.issues.length - fileCount : 0;
  return (
    <article className={s.boardCard} aria-label={boardLabel(wiring)}>
      <header className={s.boardHead}>
        <button type="button" className={s.boardToggle} aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          <Chevron size={14} />
          <span className={s.boardTitle}>{boardLabel(wiring)}</span>
          <span className={s.mono}>[board.{wiring}]</span>
        </button>
        {current && <Badge tone="success">{t("manifest:boards.statusBar")}</Badge>}
        {problems > 0 && <Badge tone="warning">{t("manifest:boards.issues", { count: problems })}</Badge>}
        <span className={s.spacer} />
        <IconButton label={t("manifest:boards.removeHint", { wiring })} onClick={() => apply((x) => removeBoard(x, wiring))}>
          <Trash2 size={14} />
        </IconButton>
      </header>
      {open && !analysis && (
        <div className={s.banner} data-tone="warning">
          <AlertTriangle size={16} />
          <span className={s.bannerText}>{t("manifest:unknownBoard", { board: wiring })}</span>
        </div>
      )}
      {open && analysis && (
        <div className={s.boardBody}>
          <PinDiagram analysis={analysis} apply={apply} />
          <Wiring analysis={analysis} apply={apply} />
          <Buses analysis={analysis} apply={apply} />
          <Sub title={t("manifest:section.backends")} hint={t("manifest:section.backendsHint")}>
            <BackendEditor kind="display" analysis={analysis} apply={apply} />
            <BackendEditor kind="touch" analysis={analysis} apply={apply} />
          </Sub>
        </div>
      )}
    </article>
  );
}

/** A titled part of a board card. */
function Sub({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <div className={s.sub}>
      <header className={s.sectionHeader}>
        <h3 className={s.subTitle}>{title}</h3>
        {hint && <span className={s.hint}>{hint}</span>}
      </header>
      {children}
    </div>
  );
}

const ADD = "__add";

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

function Requirements({ model, draggable, apply }: { model: ManifestModel; draggable: boolean; apply: Apply }) {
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
              draggable={draggable}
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
    <Sub title={t("manifest:section.wiring")} hint={t("manifest:section.wiringHint", { board: boardLabel(analysis.profile.name), wiring })}>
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
    </Sub>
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
    <Sub title={t("manifest:section.buses")} hint={t("manifest:section.busesHint")}>
      {(["spi", "i2c", "uart"] as const).map((bus) => (
        <BusRow key={bus} bus={bus} analysis={analysis} apply={apply} />
      ))}
    </Sub>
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

/** `[assets]`: name -> file. A name or file is written when its field is committed (Enter or blur). */
function Assets({ model, apply }: { model: ManifestModel; apply: Apply }) {
  const { t } = useTranslation();
  const [name, setName] = useState("");
  const [file, setFile] = useState("");
  const names = model.assets.map(([n]) => n);
  const dup = names.includes(name);
  const full = model.assets.length >= MAX_ASSETS;
  const ok = validAssetName(name) && !dup && file.trim() !== "" && !full;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (ok && apply((x) => setAsset(x, name, file.trim()))) {
      setName("");
      setFile("");
    }
  };
  return (
    <Section title={t("manifest:section.assets")} hint={t("manifest:assetsEdit.limit", { count: model.assets.length, max: MAX_ASSETS })}>
      {model.assets.length === 0 ? (
        <span className={s.muted}>{t("manifest:assets.empty")}</span>
      ) : (
        <div className={s.assetTable}>
          <span className={s.tableHead}>{t("manifest:assetsEdit.name")}</span>
          <span className={s.tableHead}>{t("manifest:assetsEdit.file")}</span>
          <span />
          {model.assets.map(([n, f]) => (
            <AssetRow key={n} name={n} file={f} taken={names} apply={apply} />
          ))}
        </div>
      )}
      <form className={s.row} onSubmit={submit}>
        <input className={inputClass} value={name} placeholder={t("manifest:assetsEdit.newName")} aria-label={t("manifest:assetsEdit.newName")} onChange={(e) => setName(e.target.value)} />
        <input className={inputClass} value={file} placeholder={t("manifest:assetsEdit.newFile")} aria-label={t("manifest:assetsEdit.newFile")} onChange={(e) => setFile(e.target.value)} />
        <Button type="submit" disabled={!ok}>
          {t("manifest:assetsEdit.add")}
        </Button>
      </form>
      {name !== "" && !validAssetName(name) && <span className={s.error}>{t("manifest:assetsEdit.badName")}</span>}
      {dup && <span className={s.error}>{t("manifest:assetsEdit.duplicate", { name })}</span>}
    </Section>
  );
}

function AssetRow({ name, file, taken, apply }: { name: string; file: string; taken: string[]; apply: Apply }) {
  const { t } = useTranslation();
  return (
    <>
      <CommitInput
        value={name}
        ariaLabel={t("manifest:assetsEdit.name")}
        onCommit={(to) => {
          if (validAssetName(to) && !taken.includes(to)) apply((x) => renameAsset(x, name, to));
        }}
      />
      <CommitInput value={file} ariaLabel={t("manifest:assetsEdit.file")} onCommit={(to) => to.trim() !== "" && apply((x) => setAsset(x, name, to.trim()))} />
      <IconButton label={t("manifest:assetsEdit.remove", { name })} onClick={() => apply((x) => setAsset(x, name, null))}>
        <X size={14} />
      </IconButton>
    </>
  );
}

/** `[defaults] i2c-replay` / `uart-replay`: files `wasmicon run` feeds the host mock. */
function Replay({ model, apply }: { model: ManifestModel; apply: Apply }) {
  const { t } = useTranslation();
  return (
    <Section title={t("manifest:section.replay")}>
      <div className={s.form}>
        <span className={s.fieldLabel}>{t("manifest:replayEdit.i2c")}</span>
        <span className={s.fieldControl}>
          <CommitInput value={model.i2cReplay ?? ""} ariaLabel={t("manifest:replayEdit.i2c")} placeholder={t("manifest:replayEdit.placeholder")} onCommit={(v) => apply((x) => setReplay(x, "i2c-replay", v.trim() || null))} />
        </span>
        <span className={s.fieldLabel}>{t("manifest:replayEdit.uart")}</span>
        <span className={s.fieldControl}>
          <CommitInput value={model.uartReplay ?? ""} ariaLabel={t("manifest:replayEdit.uart")} placeholder={t("manifest:replayEdit.placeholder")} onCommit={(v) => apply((x) => setReplay(x, "uart-replay", v.trim() || null))} />
        </span>
      </div>
    </Section>
  );
}

/** `[firmware]`: the release this project is pinned to (docs/firmware-manager.md §5). */
function Firmware({ model, apply }: { model: ManifestModel; apply: Apply }) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState("");
  const pin = model.firmware;
  const DEFAULT = "__default";
  const variantOptions: SelectOption[] = [{ value: DEFAULT, label: t("manifest:firmwareEdit.variantDefault") }, ...FIRMWARE_VARIANTS.map((v) => ({ value: v, label: v }))];
  if (!pin) {
    return (
      <Section title={t("manifest:section.firmware")} hint={t("manifest:firmwareEdit.hint")}>
        <span className={s.muted}>{t("manifest:firmware.none")}</span>
        <form
          className={s.row}
          onSubmit={(e) => {
            e.preventDefault();
            if (validFirmwareVersion(draft) && apply((x) => setFirmware(x, { version: draft, variant: null }))) setDraft("");
          }}
        >
          <input className={inputClass} value={draft} placeholder="0.1.0" aria-label={t("manifest:firmwareEdit.version")} onChange={(e) => setDraft(e.target.value.trim())} />
          <Button type="submit" disabled={!validFirmwareVersion(draft)}>
            {t("manifest:firmwareEdit.pin")}
          </Button>
        </form>
      </Section>
    );
  }
  return (
    <Section title={t("manifest:section.firmware")} hint={t("manifest:firmwareEdit.hint")}>
      <div className={s.form}>
        <span className={s.fieldLabel}>{t("manifest:firmwareEdit.version")}</span>
        <span className={s.fieldControl}>
          <CommitInput
            value={pin.version ?? ""}
            ariaLabel={t("manifest:firmwareEdit.version")}
            invalid={pin.version === null || !validFirmwareVersion(pin.version)}
            onCommit={(v) => validFirmwareVersion(v) && apply((x) => setFirmware(x, { version: v, variant: pin.variant }))}
          />
        </span>
        <span className={s.fieldLabel}>{t("manifest:firmwareEdit.variant")}</span>
        <span className={s.fieldControl}>
          <Select
            ariaLabel={t("manifest:firmwareEdit.variant")}
            value={pin.variant ?? DEFAULT}
            options={variantOptions}
            onChange={(v) => pin.version !== null && apply((x) => setFirmware(x, { version: pin.version!, variant: v === DEFAULT ? null : v }))}
          />
        </span>
      </div>
      <div className={s.row}>
        <Button variant="ghost" onClick={() => apply((x) => setFirmware(x, null))}>
          {t("manifest:firmwareEdit.unpin")}
        </Button>
      </div>
    </Section>
  );
}

/** The file's own findings, then each board's, under the board's name. */
function Issues({ model, statusBoard }: { model: ManifestModel; statusBoard: string }) {
  const { t } = useTranslation();
  const boards = useBoardAnalyses(model, statusBoard);
  const file = fileIssues(model);
  const perBoard = boards
    .map(({ wiring, analysis }) => ({ wiring, issues: analysis ? analysis.issues.slice(file.length) : [] }))
    .filter((b) => b.issues.length > 0);
  return (
    <Section title={t("manifest:section.issues")} hint={t("manifest:advisory")}>
      {file.length === 0 && perBoard.length === 0 && <span className={s.muted}>{t("manifest:noIssues")}</span>}
      {file.map((i, n) => (
        <IssueLine key={n} issue={i} />
      ))}
      {perBoard.map((b) => (
        <div key={b.wiring} className={s.issueGroup}>
          <span className={s.subTitle}>{boardLabel(b.wiring)}</span>
          {b.issues.map((i, n) => (
            <IssueLine key={n} issue={i} />
          ))}
        </div>
      ))}
    </Section>
  );
}
