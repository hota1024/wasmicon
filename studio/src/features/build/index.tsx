// Build feature: the AssemblyScript build in a worker, the Build and Problems panels and the build commands.

import { ChevronDown, ChevronRight, CircleCheck, CircleX, Info, LoaderCircle, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Diagnostic } from "../../core/build/types";
import type { Command } from "../../core/commands";
import { useProject } from "../../state/project";
import { revealInEditor } from "../editor";
import { runBuild } from "./run";
import { useBuild } from "./store";
import s from "./build.module.css";

export { ensureBuilt, runBuild } from "./run";
export { useBuild } from "./store";

/** Formats a byte count the way the panels and the device toolbar show sizes. */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  return `${(n / 1024).toFixed(1)} KiB`;
}

export function BuildPanel() {
  const { t } = useTranslation();
  const status = useBuild((st) => st.status);
  const log = useBuild((st) => st.log);
  const last = useBuild((st) => st.last);
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [log, status]);

  if (status === "idle") return <div className={s.empty}>{t("build:panel.idle")}</div>;
  const errors = last?.diagnostics.filter((d) => d.severity === "error").length ?? 0;
  const warnings = last?.diagnostics.filter((d) => d.severity === "warning").length ?? 0;
  return (
    <div ref={scroller} className={s.log} role="log" aria-live="polite">
      {log.map((line, i) => (
        <div key={i} className={s.logLine} data-command={line.startsWith("$ ") || undefined}>
          {line}
        </div>
      ))}
      {status === "building" && (
        <div className={s.summary}>
          <LoaderCircle size={13} className={s.spin} />
          {t("build:panel.building")}
        </div>
      )}
      {status === "succeeded" && last && (
        <div className={s.summary} data-tone="success">
          <CircleCheck size={13} />
          {t("build:panel.succeeded", {
            path: last.outPath ?? "",
            size: formatBytes(last.wasm?.length ?? 0),
            duration: (last.durationMs / 1000).toFixed(2),
          })}
          {warnings > 0 && <span className={s.summaryExtra}>{t("build:panel.warnings", { count: warnings })}</span>}
        </div>
      )}
      {status === "failed" && last && (
        <div className={s.summary} data-tone="danger">
          <CircleX size={13} />
          {t("build:panel.failed", { count: errors, duration: (last.durationMs / 1000).toFixed(2) })}
        </div>
      )}
    </div>
  );
}

/** Whether a diagnostic's path is a file of the project (not the standard library or the bindings). */
function inProject(path: string | undefined): path is string {
  return !!path && !path.startsWith("~lib/") && !path.startsWith("node_modules/");
}

function SeverityIcon({ severity }: { severity: Diagnostic["severity"] }) {
  if (severity === "error") return <CircleX size={13} className={s.iconError} />;
  if (severity === "warning") return <TriangleAlert size={13} className={s.iconWarning} />;
  return <Info size={13} className={s.iconInfo} />;
}

export function ProblemsPanel() {
  const { t } = useTranslation();
  const diagnostics = useBuild((st) => st.diagnostics);
  const status = useBuild((st) => st.status);
  const hasProject = useProject((st) => st.fs !== null);
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});

  const groups = useMemo(() => {
    const map = new Map<string, Diagnostic[]>();
    for (const d of diagnostics) {
      const key = d.path ?? "";
      map.set(key, [...(map.get(key) ?? []), d]);
    }
    // Files in name order; diagnostics without a file last.
    return [...map.entries()].sort(([a], [b]) => (a === "" ? 1 : b === "" ? -1 : a.localeCompare(b)));
  }, [diagnostics]);

  if (!hasProject) return <div className={s.empty}>{t("build:problems.noProject")}</div>;
  if (diagnostics.length === 0) {
    return <div className={s.empty}>{status === "building" ? t("build:panel.building") : t("build:problems.none")}</div>;
  }
  return (
    <div className={s.problems} role="tree" aria-label={t("build:problems.label")}>
      {groups.map(([path, list]) => {
        const open = !collapsed[path];
        return (
          <div key={path} role="treeitem" aria-expanded={open}>
            <button
              type="button"
              className={s.group}
              onClick={() => setCollapsed((c) => ({ ...c, [path]: open }))}
            >
              {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
              <span className={s.groupName}>{path === "" ? t("build:problems.general") : path}</span>
              <span className={s.count}>{list.length}</span>
            </button>
            {open && (
              <div role="group">
                {list.map((d, i) => {
                  const clickable = inProject(d.path);
                  return (
                    <button
                      key={i}
                      type="button"
                      role="treeitem"
                      className={s.problem}
                      data-static={!clickable || undefined}
                      onClick={() => clickable && void revealInEditor(d.path as string, d.line, d.column)}
                    >
                      <SeverityIcon severity={d.severity} />
                      <span className={s.message}>{d.message}</span>
                      {d.code && <span className={s.code}>{d.code}</span>}
                      {d.line !== undefined && (
                        <span className={s.position}>
                          {t("build:problems.position", { line: d.line, column: d.column ?? 1 })}
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

export function commands(): Command[] {
  return [
    {
      id: "build.run",
      title: "build:command.build",
      category: "build",
      keybinding: "Mod+Shift+B",
      when: () => useProject.getState().fs !== null,
      run: async () => {
        await runBuild();
      },
    },
  ];
}
