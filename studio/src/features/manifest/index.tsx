// wasmicon.toml editor feature: the visual and text views of one buffer, the Pins side bar view and commands.

import { Toggle } from "@base-ui/react/toggle";
import { ToggleGroup } from "@base-ui/react/toggle-group";
import { Redo2, Undo2 } from "lucide-react";
import { type KeyboardEvent, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { boardLabel, profileByName } from "../../core/boards";
import type { Command } from "../../core/commands";
import { useProject } from "../../state/project";
import { Button, IconButton } from "../../ui/primitives";
import { CodeEditor } from "../editor";
import { type ManifestMode, useManifestMode, useManifestUi } from "./store";
import { MANIFEST_PATH, useManifest } from "./useManifest";
import { VisualEditor } from "./VisualEditor";
import s from "./manifest.module.css";

/** Edits `path` (a wasmicon.toml); both views write the same project buffer. */
export function ManifestEditor({ path }: { path: string }) {
  const { t } = useTranslation();
  const mode = useManifestMode(path);
  const setMode = useManifestUi((st) => st.setMode);
  const doc = useManifest(path, true);
  const profile = profileByName(doc.board);

  // Visual edits have their own undo; the text view keeps Monaco's.
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (mode !== "visual" || !(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== "z") return;
    const target = e.target as HTMLElement;
    if (target.closest("input, textarea")) return;
    e.preventDefault();
    if (e.shiftKey) doc.redo();
    else doc.undo();
  };

  return (
    <div className={s.root} onKeyDown={onKeyDown}>
      <div className={s.toolbar}>
        <ToggleGroup
          className={s.segmented}
          aria-label={t("manifest:mode.label")}
          value={[mode]}
          onValueChange={(v: unknown[]) => {
            const next = v[0];
            if (next === "visual" || next === "text") setMode(path, next as ManifestMode);
          }}
        >
          <Toggle className={s.segment} value="visual">
            {t("manifest:mode.visual")}
          </Toggle>
          <Toggle className={s.segment} value="text">
            {t("manifest:mode.text")}
          </Toggle>
        </ToggleGroup>
        <span>
          {t("manifest:boardLine", { board: boardLabel(doc.board) })}
          {profile && profile.wiring !== profile.name && ` (${t("manifest:readsWiring", { wiring: profile.wiring })})`}
        </span>
        {mode === "visual" && (
          <span className={s.history}>
            <IconButton label={t("manifest:history.undo")} shortcut="Mod+Z" disabled={!doc.canUndo} onClick={() => doc.undo()}>
              <Undo2 size={14} />
            </IconButton>
            <IconButton label={t("manifest:history.redo")} shortcut="Mod+Shift+Z" disabled={!doc.canRedo} onClick={() => doc.redo()}>
              <Redo2 size={14} />
            </IconButton>
          </span>
        )}
      </div>
      {mode === "text" ? (
        <div className={s.textBody}>
          <CodeEditor path={path} value={doc.text ?? ""} onChange={(v) => useProject.getState().setText(path, v)} />
        </div>
      ) : (
        <div className={s.body}>
          <VisualEditor doc={doc} onOpenText={() => setMode(path, "text")} />
        </div>
      )}
    </div>
  );
}

/** Side bar view: the required roles and their GPIO on the selected board. */
export function PinsView() {
  const { t } = useTranslation();
  const fs = useProject((st) => st.fs);
  const loaded = useProject((st) => st.buffers[MANIFEST_PATH] !== undefined);
  const treeVersion = useProject((st) => st.treeVersion);
  const [missing, setMissing] = useState(false);
  const doc = useManifest(MANIFEST_PATH);

  useEffect(() => {
    if (!fs || loaded) return;
    let live = true;
    void fs
      .exists(MANIFEST_PATH)
      .then(async (ok) => {
        if (!live) return;
        setMissing(!ok);
        if (ok) await useProject.getState().load(MANIFEST_PATH);
      })
      .catch(() => live && setMissing(true));
    return () => {
      live = false;
    };
  }, [fs, loaded, treeVersion]);

  if (!fs) return <div className={s.side}><span className={s.muted}>{t("manifest:pinsView.noProject")}</span></div>;
  if (!loaded) {
    return <div className={s.side}>{missing && <span className={s.muted}>{t("manifest:pinsView.noManifest")}</span>}</div>;
  }
  const a = doc.analysis;
  const errors = a?.issues.filter((i) => i.severity !== "info").length ?? 0;
  return (
    <div className={s.side}>
      <span className={s.muted}>{t("manifest:boardLine", { board: boardLabel(doc.board) })}</span>
      {doc.parseError !== null && <span className={s.error}>{t("manifest:parseError.title")}</span>}
      {doc.model && doc.model.pinRoles.length === 0 && <span className={s.muted}>{t("manifest:pinsView.noRoles")}</span>}
      {doc.model && a && (
        <div>
          {doc.model.pinRoles.map((role) => {
            const v = a.tables.roles[role];
            const text = v?.kind === "pin" ? t("manifest:wiring.gpio", { gpio: v.pin }) : v?.kind === "none" ? t("manifest:pinsView.none") : t("manifest:pinsView.missing");
            return (
              <div key={role} className={s.sideRow}>
                <span className={s.sideRole}>{role}</span>
                <span className={s.sidePin} data-missing={!v || v.kind === "invalid"}>
                  {text}
                </span>
              </div>
            );
          })}
        </div>
      )}
      {errors > 0 && <span className={s.error}>{t("manifest:pinsView.issues", { count: errors })}</span>}
      <Button onClick={() => void openManifest("visual")}>{t("manifest:pinsView.open")}</Button>
    </div>
  );
}

async function openManifest(mode: ManifestMode): Promise<void> {
  useManifestUi.getState().setMode(MANIFEST_PATH, mode);
  await useProject.getState().openFile(MANIFEST_PATH);
}

const hasProject = () => useProject.getState().fs !== null;
const manifestActive = () => {
  const a = useProject.getState().active;
  return a !== null && (a === MANIFEST_PATH || a.endsWith(`/${MANIFEST_PATH}`));
};

export function commands(): Command[] {
  return [
    { id: "manifest.openVisual", title: "manifest:command.openVisual", category: "project", when: hasProject, run: () => openManifest("visual") },
    { id: "manifest.openText", title: "manifest:command.openText", category: "project", when: hasProject, run: () => openManifest("text") },
    {
      id: "manifest.toggleMode",
      title: "manifest:command.toggleMode",
      category: "editor",
      when: manifestActive,
      run: () => {
        const path = useProject.getState().active;
        if (!path) return;
        const ui = useManifestUi.getState();
        ui.setMode(path, (ui.modes[path] ?? "visual") === "visual" ? "text" : "visual");
      },
    },
  ];
}

