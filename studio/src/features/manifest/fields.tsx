// Small inputs of the visual wasmicon.toml view that write on commit (Enter or leaving the field), not per keystroke.
//
// Writing per keystroke would put every half-typed value into the buffer and
// the undo stack; committing once keeps one step per change.

import { type ReactNode, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { cx, inputClass } from "../../ui/primitives";
import { IssueLine } from "./IssueLine";
import type { Issue } from "./model";
import s from "./manifest.module.css";

/** A text input that commits its value on Enter or blur; Escape restores the written value. */
export function CommitInput({
  value,
  onCommit,
  ariaLabel,
  placeholder,
  mono = true,
  invalid,
}: {
  value: string;
  onCommit: (value: string) => void;
  ariaLabel: string;
  placeholder?: string;
  mono?: boolean;
  invalid?: boolean;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const commit = () => {
    if (draft !== value) onCommit(draft);
  };
  return (
    <input
      className={cx(inputClass, mono && s.monoInput)}
      value={draft}
      placeholder={placeholder}
      aria-label={ariaLabel}
      aria-invalid={invalid || undefined}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
        if (e.key === "Escape") setDraft(value);
      }}
    />
  );
}

/** A non-negative integer input; commits null when cleared and ignores text that is not a number. */
export function NumberInput({
  value,
  onCommit,
  ariaLabel,
  max,
}: {
  value: number | null;
  onCommit: (value: number | null) => void;
  ariaLabel: string;
  max?: number;
}) {
  const { t } = useTranslation();
  const written = value === null ? "" : String(value);
  const [draft, setDraft] = useState(written);
  useEffect(() => setDraft(written), [written]);
  const ok = draft === "" || (/^\d+$/.test(draft) && (max === undefined || Number(draft) <= max));
  const commit = () => {
    if (!ok || draft === written) return;
    onCommit(draft === "" ? null : Number(draft));
  };
  return (
    <span className={s.fieldStack}>
      <input
        className={cx(inputClass, s.monoInput, s.numberInput)}
        inputMode="numeric"
        value={draft}
        aria-label={ariaLabel}
        aria-invalid={!ok || undefined}
        onChange={(e) => setDraft(e.target.value.trim())}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit();
          if (e.key === "Escape") setDraft(written);
        }}
      />
      {!ok && <span className={s.error}>{t("manifest:field.notNumber", { max: max ?? "" })}</span>}
    </span>
  );
}

/** One row of a two-column form: label, control, and the issues about this field under it. */
export function FieldRow({ label, issues = [], children }: { label: ReactNode; issues?: Issue[]; children: ReactNode }) {
  return (
    <>
      <span className={s.fieldLabel}>{label}</span>
      <span className={s.fieldControl}>{children}</span>
      {issues.length > 0 && (
        <div className={s.cellIssues}>
          {issues.map((i, n) => (
            <IssueLine key={n} issue={i} />
          ))}
        </div>
      )}
    </>
  );
}
