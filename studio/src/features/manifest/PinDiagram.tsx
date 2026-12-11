// The GPIO grid of the selected board: one cell per GPIO, colored by what uses it, with role assignment.
//
// It is a grid of GPIO numbers on purpose. Physical header layouts would have
// to come from a verified source, and the repository has none, so every board
// gets the same grid.

import { Popover } from "@base-ui/react/popover";
import { type DragEvent, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button, inputClass } from "../../ui/primitives";
import type { Analysis, PinCell, PinState, PinUse } from "./model";
import { validRoleName } from "./model";
import { assignRole, setRole } from "./ops";
import s from "./manifest.module.css";

/** MIME type of a role chip being dragged onto a pin. */
export const ROLE_DRAG_TYPE = "application/x-wasmicon-role";

const STATES: PinState[] = ["free", "reserved", "bus", "assigned", "conflict"];

type Apply = (edit: (text: string) => string) => boolean;

export function PinDiagram({ analysis, apply }: { analysis: Analysis; apply: Apply }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<number | null>(null);
  const [dropOn, setDropOn] = useState<number | null>(null);
  const { wiring } = analysis;
  const label = usePinUseLabel();

  const assign = (role: string, gpio: number, replace?: string) =>
    apply((text) => assignRole(text, wiring, analysis.roles, role, gpio, replace)) && setOpen(null);

  const onDrop = (e: DragEvent, cell: PinCell) => {
    e.preventDefault();
    setDropOn(null);
    const role = e.dataTransfer.getData(ROLE_DRAG_TYPE);
    const here = cell.uses.filter((u) => u.kind === "role").map((u) => u.label);
    if (role && canTakeRole(cell) && !here.includes(role)) assign(role, cell.gpio, here.length === 1 ? here[0] : undefined);
  };

  return (
    <div className={s.popupGroup}>
      <div className={s.legend} aria-label={t("manifest:pin.legend")}>
        {STATES.map((st) => (
          <span key={st} className={s.legendItem}>
            <span className={s.swatch} data-state={st} />
            {t(`manifest:pin.${st}`)}
          </span>
        ))}
      </div>
      <div className={s.grid}>
        {analysis.pins.map((cell) => (
          <Popover.Root key={cell.gpio} open={open === cell.gpio} onOpenChange={(o) => setOpen(o ? cell.gpio : null)}>
            <Popover.Trigger
              className={s.pin}
              data-state={cell.state}
              data-drop={dropOn === cell.gpio}
              aria-label={t("manifest:pin.label", { gpio: cell.gpio, state: t(`manifest:pin.${cell.state}`) })}
              onDragOver={(e) => {
                if (!canTakeRole(cell) || !e.dataTransfer.types.includes(ROLE_DRAG_TYPE)) return;
                e.preventDefault();
                setDropOn(cell.gpio);
              }}
              onDragLeave={() => setDropOn((d) => (d === cell.gpio ? null : d))}
              onDrop={(e) => onDrop(e, cell)}
            >
              <span className={s.pinNumber}>{cell.gpio}</span>
              <span className={s.pinLabel}>{cell.uses.map(label).join(", ")}</span>
            </Popover.Trigger>
            <Popover.Portal>
              <Popover.Positioner sideOffset={6}>
                <Popover.Popup className={s.popup}>
                  <PinPopup cell={cell} analysis={analysis} apply={apply} assign={assign} close={() => setOpen(null)} />
                </Popover.Popup>
              </Popover.Positioner>
            </Popover.Portal>
          </Popover.Root>
        ))}
      </div>
      <span className={s.hint}>{t("manifest:pin.dropHint")}</span>
    </div>
  );
}

/** A pin can take a role when nothing but roles uses it and it is not reserved. */
function canTakeRole(cell: PinCell): boolean {
  return !cell.reserved && cell.uses.every((u) => u.kind === "role");
}

/** Display text of one use of a pin. */
export function usePinUseLabel(): (u: PinUse) => string {
  const { t } = useTranslation();
  return (u) =>
    u.kind === "fixedBus" ? t("manifest:pin.fixedBus") : u.isDefault ? t("manifest:pin.defaultBus", { label: u.label }) : u.label;
}

function PinPopup({
  cell,
  analysis,
  apply,
  assign,
  close,
}: {
  cell: PinCell;
  analysis: Analysis;
  apply: Apply;
  assign: (role: string, gpio: number, replace?: string) => void;
  close: () => void;
}) {
  const { t } = useTranslation();
  const label = usePinUseLabel();
  const [name, setName] = useState("");
  const { wiring } = analysis;
  const here = cell.uses.filter((u) => u.kind === "role").map((u) => u.label);
  const others = analysis.roles.filter((r) => !here.includes(r));
  const pinOf = (role: string) => {
    const v = analysis.tables.roles[role];
    return v?.kind === "pin" ? v.pin : null;
  };
  const issues = analysis.issues.filter((i) => i.gpio === cell.gpio);
  const nameOk = validRoleName(name);
  const takes = canTakeRole(cell);

  return (
    <>
      <Popover.Title className={s.popupTitle}>{t("manifest:pin.title", { gpio: cell.gpio })}</Popover.Title>
      <Popover.Description className={s.hint}>{t(`manifest:pin.${cell.state}`)}</Popover.Description>
      {cell.uses.length > 0 && (
        <ul className={s.uses}>
          {cell.uses.map((u) => (
            <li key={`${u.kind}:${u.label}`}>{label(u)}</li>
          ))}
        </ul>
      )}
      {issues.map((i, n) => (
        <span key={n} className={s.error}>
          {t(`manifest:issue.${i.code}`, i.params)}
        </span>
      ))}
      {!takes && <span className={s.hint}>{t("manifest:pin.noActions")}</span>}
      {here.map((role) => (
        <div key={role} className={s.popupGroup}>
          <button type="button" className={s.menuItem} onClick={() => apply((x) => setRole(x, wiring, role, null)) && close()}>
            {t("manifest:pin.unassign", { role })}
          </button>
          <button type="button" className={s.menuItem} onClick={() => apply((x) => setRole(x, wiring, role, "none")) && close()}>
            {t("manifest:pin.setNone", { role })}
          </button>
        </div>
      ))}
      {takes && (
        <div className={s.popupGroup}>
          <span className={s.popupLabel}>{here.length ? t("manifest:pin.reassign") : t("manifest:pin.assignRole")}</span>
          {others.length === 0 && <span className={s.hint}>{t("manifest:pin.noRoles")}</span>}
          {others.map((role) => {
            const at = pinOf(role);
            return (
              <button
                key={role}
                type="button"
                className={s.menuItem}
                onClick={() => assign(role, cell.gpio, here.length === 1 ? here[0] : undefined)}
              >
                <span className={s.roleName}>{role}</span>
                {at !== null && <span className={s.menuItemHint}>{t("manifest:pin.currentPin", { gpio: at })}</span>}
              </button>
            );
          })}
        </div>
      )}
      {takes && (
        <form
          className={s.popupGroup}
          onSubmit={(e) => {
            e.preventDefault();
            if (nameOk && !analysis.roles.includes(name)) assign(name, cell.gpio, here.length === 1 ? here[0] : undefined);
          }}
        >
          <span className={s.popupLabel}>{t("manifest:pin.assignNew")}</span>
          <div className={s.row}>
            <input
              className={inputClass}
              value={name}
              placeholder={t("manifest:requirements.newRole")}
              aria-label={t("manifest:requirements.newRole")}
              onChange={(e) => setName(e.target.value)}
            />
            <Button type="submit" disabled={!nameOk || analysis.roles.includes(name)}>
              {t("manifest:requirements.add")}
            </Button>
          </div>
          {name !== "" && !nameOk && <span className={s.error}>{t("manifest:requirements.invalidName")}</span>}
        </form>
      )}
    </>
  );
}
