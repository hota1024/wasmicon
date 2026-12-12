// The pins of one board, colored by what uses them, with role assignment: a picture of the board's headers, or a grid of GPIO numbers.
//
// The picture is drawn only from a layout in the generated board data
// (tools/studio-data/layouts), each taken from the board maker's pinout. A
// board without one gets the grid, and GPIOs that reach no header (on-board
// parts, the flash) are listed as a grid under the picture.

import { Popover } from "@base-ui/react/popover";
import { type DragEvent, type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";
import type { BoardLayout, LayoutHeader, LayoutPin } from "../../core/boards";
import { Button, inputClass } from "../../ui/primitives";
import type { Analysis, PinCell, PinState, PinUse } from "./model";
import { validRoleName } from "./model";
import { assignRole, setRole } from "./ops";
import s from "./manifest.module.css";

/** MIME type of a role chip being dragged onto a pin. */
export const ROLE_DRAG_TYPE = "application/x-wasmicon-role";

const STATES: PinState[] = ["free", "reserved", "bus", "assigned", "conflict"];

type Apply = (edit: (text: string) => string) => boolean;

/** What every pin control shares: the open popup, the drop target and the assignment. */
interface PinUi {
  analysis: Analysis;
  apply: Apply;
  open: number | null;
  setOpen: (gpio: number | null) => void;
  dropOn: number | null;
  setDropOn: (f: (d: number | null) => number | null) => void;
  assign: (role: string, gpio: number, replace?: string) => void;
}

export function PinDiagram({ analysis, apply }: { analysis: Analysis; apply: Apply }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<number | null>(null);
  const [dropOn, setDropOnState] = useState<number | null>(null);
  const layout = analysis.profile.layout;
  const [view, setView] = useState<"board" | "grid">(layout ? "board" : "grid");
  const ui: PinUi = {
    analysis,
    apply,
    open,
    setOpen,
    dropOn,
    setDropOn: (f) => setDropOnState(f),
    assign: (role, gpio, replace) => apply((text) => assignRole(text, analysis.wiring, analysis.roles, role, gpio, replace)) && setOpen(null),
  };

  const onHeaders = new Set(layout?.headers.flatMap((h) => h.pins.map((p) => p.gpio)).filter((g): g is number => g !== null));
  const elsewhere = analysis.pins.filter((c) => !onHeaders.has(c.gpio));

  return (
    <div className={s.popupGroup}>
      <div className={s.diagramBar}>
        <div className={s.legend} aria-label={t("manifest:pin.legend")}>
          {STATES.map((st) => (
            <span key={st} className={s.legendItem}>
              <span className={s.swatch} data-state={st} />
              {t(`manifest:pin.${st}`)}
            </span>
          ))}
        </div>
        {layout && (
          <Button variant="ghost" onClick={() => setView((v) => (v === "board" ? "grid" : "board"))}>
            {t(view === "board" ? "manifest:pin.showGrid" : "manifest:pin.showBoard")}
          </Button>
        )}
      </div>
      {layout && view === "board" ? (
        <>
          <BoardPicture layout={layout} ui={ui} />
          {elsewhere.length > 0 && (
            <>
              <span className={s.hint}>{t("manifest:pin.elsewhere")}</span>
              <div className={s.grid}>
                {elsewhere.map((cell) => (
                  <PinControl key={cell.gpio} cell={cell} ui={ui} className={s.pin}>
                    <GridFace cell={cell} />
                  </PinControl>
                ))}
              </div>
            </>
          )}
          <span className={s.hint}>{t("manifest:pin.source", { title: layout.title, sources: layout.sources.join(", ") })}</span>
        </>
      ) : (
        <div className={s.grid}>
          {analysis.pins.map((cell) => (
            <PinControl key={cell.gpio} cell={cell} ui={ui} className={s.pin}>
              <GridFace cell={cell} />
            </PinControl>
          ))}
        </div>
      )}
      <span className={s.hint}>{t("manifest:pin.dropHint")}</span>
    </div>
  );
}

function GridFace({ cell }: { cell: PinCell }) {
  const label = usePinUseLabel();
  return (
    <>
      <span className={s.pinNumber}>{cell.gpio}</span>
      <span className={s.pinLabel}>{cell.uses.map(label).join(", ")}</span>
    </>
  );
}

/**
 * The board's outline with its headers along the edges. Each header pin is
 * a pad with the board's printed label beside it; GPIO pads open the same
 * popup as the grid's cells.
 */
function BoardPicture({ layout, ui }: { layout: BoardLayout; ui: PinUi }) {
  const { t } = useTranslation();
  const on = (edge: LayoutHeader["edge"]) => layout.headers.filter((h) => h.edge === edge);
  return (
    <div className={s.board} role="group" aria-label={t("manifest:pin.picture", { title: layout.title })}>
      <div className={s.boardLeft}>
        {on("left").map((h) => (
          <Header key={h.name} header={h} ui={ui} />
        ))}
      </div>
      <div className={s.boardOutline}>
        {layout.top && <span className={s.boardEdge}>{layout.top}</span>}
        <span className={s.boardName}>
          {layout.title}
          <span className={s.boardView}>{layout.view}</span>
        </span>
        {layout.bottom && <span className={s.boardEdge}>{layout.bottom}</span>}
      </div>
      <div className={s.boardRight}>
        {on("right").map((h) => (
          <Header key={h.name} header={h} ui={ui} />
        ))}
      </div>
    </div>
  );
}

function Header({ header, ui }: { header: LayoutHeader; ui: PinUi }) {
  return (
    <div className={s.header} data-edge={header.edge} aria-label={header.name}>
      {header.pins.map((pin) => (
        <HeaderPin key={pin.number} pin={pin} edge={header.edge} ui={ui} />
      ))}
    </div>
  );
}

function HeaderPin({ pin, edge, ui }: { pin: LayoutPin; edge: LayoutHeader["edge"]; ui: PinUi }) {
  const { t } = useTranslation();
  const label = usePinUseLabel();
  const cell = pin.gpio === null ? undefined : ui.analysis.pins[pin.gpio];
  const uses = cell ? cell.uses.map(label).join(", ") : "";
  const face = (
    <>
      <span className={s.pad} data-kind={pin.kind} data-state={cell?.state} />
      <span className={s.padText}>
        <span className={s.padLabel}>{pin.label}</span>
        {uses && <span className={s.padUse}>{uses}</span>}
      </span>
    </>
  );
  if (!cell) {
    return (
      <span className={s.headerPin} data-edge={edge} title={t("manifest:pin.padTitle", { number: pin.number, label: pin.label })}>
        {face}
      </span>
    );
  }
  return (
    <PinControl cell={cell} ui={ui} className={s.headerPin} edge={edge}>
      {face}
    </PinControl>
  );
}

/** A pin that opens the popup on click and takes a dragged role. */
function PinControl({ cell, ui, className, edge, children }: { cell: PinCell; ui: PinUi; className: string | undefined; edge?: string; children: ReactNode }) {
  const { t } = useTranslation();
  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    ui.setDropOn(() => null);
    const role = e.dataTransfer.getData(ROLE_DRAG_TYPE);
    const here = cell.uses.filter((u) => u.kind === "role").map((u) => u.label);
    if (role && canTakeRole(cell) && !here.includes(role)) ui.assign(role, cell.gpio, here.length === 1 ? here[0] : undefined);
  };
  return (
    <Popover.Root open={ui.open === cell.gpio} onOpenChange={(o) => ui.setOpen(o ? cell.gpio : null)}>
      <Popover.Trigger
        className={className}
        data-state={cell.state}
        data-drop={ui.dropOn === cell.gpio}
        data-edge={edge}
        aria-label={t("manifest:pin.label", { gpio: cell.gpio, state: t(`manifest:pin.${cell.state}`) })}
        onDragOver={(e) => {
          if (!canTakeRole(cell) || !e.dataTransfer.types.includes(ROLE_DRAG_TYPE)) return;
          e.preventDefault();
          ui.setDropOn(() => cell.gpio);
        }}
        onDragLeave={() => ui.setDropOn((d) => (d === cell.gpio ? null : d))}
        onDrop={onDrop}
      >
        {children}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner sideOffset={6}>
          <Popover.Popup className={s.popup}>
            <PinPopup cell={cell} analysis={ui.analysis} apply={ui.apply} assign={ui.assign} close={() => ui.setOpen(null)} />
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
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
