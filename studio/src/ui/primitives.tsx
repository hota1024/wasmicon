// Shared controls built on Base UI. Features use these instead of styling their own.

import { Dialog as BaseDialog } from "@base-ui/react/dialog";
import { Select as BaseSelect } from "@base-ui/react/select";
import { Tooltip as BaseTooltip } from "@base-ui/react/tooltip";
import { Check, ChevronsUpDown, FlaskConical } from "lucide-react";
import type { ButtonHTMLAttributes, ReactElement, ReactNode } from "react";
import { forwardRef } from "react";
import { useTranslation } from "react-i18next";
import { formatBinding } from "../core/commands";
import s from "./primitives.module.css";

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "default" | "primary" | "ghost" | "danger";
};

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = "default", className, ...rest },
  ref,
) {
  return <button ref={ref} type="button" className={cx(s.button, className)} data-variant={variant} {...rest} />;
});

/** An icon-only button with a tooltip. `label` is also the accessible name. */
export function IconButton({
  label,
  shortcut,
  active,
  children,
  side = "bottom",
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  label: string;
  shortcut?: string;
  active?: boolean;
  side?: "top" | "bottom" | "left" | "right";
  children: ReactNode;
}) {
  return (
    <Tooltip label={label} shortcut={shortcut} side={side}>
      <button type="button" aria-label={label} className={s.iconButton} data-active={active} {...rest}>
        {children}
      </button>
    </Tooltip>
  );
}

export function Tooltip({
  label,
  shortcut,
  side = "bottom",
  children,
}: {
  label: string;
  shortcut?: string;
  side?: "top" | "bottom" | "left" | "right";
  children: ReactElement;
}) {
  return (
    <BaseTooltip.Root>
      <BaseTooltip.Trigger render={children} />
      <BaseTooltip.Portal>
        <BaseTooltip.Positioner side={side} sideOffset={6}>
          <BaseTooltip.Popup className={s.tooltip}>
            {label}
            {shortcut && <span className={s.tooltipKey}>{formatBinding(shortcut)}</span>}
          </BaseTooltip.Popup>
        </BaseTooltip.Positioner>
      </BaseTooltip.Portal>
    </BaseTooltip.Root>
  );
}

export const TooltipProvider = BaseTooltip.Provider;

export interface SelectOption {
  value: string;
  label: string;
  hint?: string;
}

export function Select({
  value,
  onChange,
  options,
  ariaLabel,
  icon,
}: {
  value: string;
  onChange: (value: string) => void;
  options: SelectOption[];
  ariaLabel: string;
  icon?: ReactNode;
}) {
  const current = options.find((o) => o.value === value);
  return (
    <BaseSelect.Root value={value} onValueChange={(v) => v !== null && onChange(v as string)}>
      <BaseSelect.Trigger className={s.selectTrigger} aria-label={ariaLabel}>
        {icon}
        <span className={s.selectValue}>{current?.label ?? value}</span>
        <ChevronsUpDown size={12} />
      </BaseSelect.Trigger>
      <BaseSelect.Portal>
        <BaseSelect.Positioner sideOffset={4} alignItemWithTrigger={false}>
          <BaseSelect.Popup className={s.selectPopup}>
            <BaseSelect.List>
              {options.map((o) => (
                <BaseSelect.Item key={o.value} value={o.value} className={s.selectItem}>
                  <BaseSelect.ItemIndicator className={s.selectItemIndicator}>
                    <Check size={12} />
                  </BaseSelect.ItemIndicator>
                  <BaseSelect.ItemText>{o.label}</BaseSelect.ItemText>
                  {o.hint && <span className={s.selectItemHint}>{o.hint}</span>}
                </BaseSelect.Item>
              ))}
            </BaseSelect.List>
          </BaseSelect.Popup>
        </BaseSelect.Positioner>
      </BaseSelect.Portal>
    </BaseSelect.Root>
  );
}

/** A modal dialog with a title, a body and a footer of actions. */
export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  children?: ReactNode;
  footer?: ReactNode;
}) {
  return (
    <BaseDialog.Root open={open} onOpenChange={onOpenChange}>
      <BaseDialog.Portal>
        <BaseDialog.Backdrop className={s.backdrop} />
        <BaseDialog.Popup className={s.dialog}>
          <div className={s.dialogHeader}>
            <BaseDialog.Title className={s.dialogTitle}>{title}</BaseDialog.Title>
            {description && <BaseDialog.Description className={s.dialogDescription}>{description}</BaseDialog.Description>}
          </div>
          {children && <div className={s.dialogBody}>{children}</div>}
          {footer && <div className={s.dialogFooter}>{footer}</div>}
        </BaseDialog.Popup>
      </BaseDialog.Portal>
    </BaseDialog.Root>
  );
}

export function Badge({ tone, children }: { tone?: "warning" | "success" | "danger"; children: ReactNode }) {
  return (
    <span className={s.badge} data-tone={tone}>
      {children}
    </span>
  );
}

/** Marks a feature whose device side is simulated. Every simulated action shows it. */
export function SimulatedBadge() {
  const { t } = useTranslation();
  return (
    <Tooltip label={t("common:simulatedHint")}>
      <span className={s.badge} data-tone="warning">
        <FlaskConical size={10} />
        {t("common:simulated")}
      </span>
    </Tooltip>
  );
}

export function Kbd({ binding }: { binding: string }) {
  return <kbd className={s.kbd}>{formatBinding(binding)}</kbd>;
}

export const inputClass = s.input;

export function cx(...names: Array<string | false | null | undefined>): string {
  return names.filter(Boolean).join(" ");
}
