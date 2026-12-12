// One advisory problem of wasmicon.toml, with its severity icon and message.

import { AlertCircle, AlertTriangle, Info } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Issue } from "./model";
import s from "./manifest.module.css";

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
