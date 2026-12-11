// The welcome screen shown in the editor area while no project is open: start actions and recent projects.

import { FolderOpen, FolderRoot, HardDrive, Plus, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getCommand } from "../../core/commands";
import { Button, IconButton, Kbd } from "../../ui/primitives";
import { openFolder, openRecent } from "./actions";
import { hasFsa } from "./fsa";
import { type RecentProject, listRecent, readLast } from "./recent";
import { useProjectUi } from "./store";
import s from "./project.module.css";

/** Recent projects, with the last project first so a folder waiting for permission is one click away. */
function useRecent(): RecentProject[] | null {
  const version = useProjectUi((st) => st.recentVersion);
  const [list, setList] = useState<RecentProject[] | null>(null);
  useEffect(() => {
    let live = true;
    void listRecent().then((all) => {
      if (!live) return;
      const last = readLast();
      const i = last ? all.findIndex((p) => p.storage === last.storage && p.id === last.id) : -1;
      if (i > 0) all.unshift(...all.splice(i, 1));
      setList(all);
    });
    return () => {
      live = false;
    };
  }, [version]);
  return list;
}

export function Welcome() {
  const { t } = useTranslation();
  const recent = useRecent();
  const setNewOpen = useProjectUi((st) => st.setNewOpen);
  const setDeleteTarget = useProjectUi((st) => st.setDeleteTarget);
  const fsa = hasFsa();
  const newKey = getCommand("project.new")?.keybinding;
  const shown = recent?.filter((p) => p.storage === "opfs" || fsa) ?? null;

  return (
    <div className={s.welcome}>
      <div className={s.welcomeInner}>
        <header>
          <h1 className={s.welcomeTitle}>{t("common:appName")}</h1>
          <p className={s.welcomeSubtitle}>{t("project:welcome.subtitle")}</p>
        </header>

        <section>
          <h2 className={s.welcomeHeading}>{t("project:welcome.start")}</h2>
          <div className={s.welcomeActions}>
            <Button variant="primary" onClick={() => setNewOpen(true)}>
              <Plus size={14} />
              {t("project:welcome.newProject")}
              {newKey && <Kbd binding={newKey} />}
            </Button>
            {fsa && (
              <Button onClick={() => void openFolder()}>
                <FolderOpen size={14} />
                {t("project:welcome.openFolder")}
              </Button>
            )}
          </div>
          {!fsa && <p className={s.note}>{t("project:welcome.noFsa")}</p>}
        </section>

        <section>
          <h2 className={s.welcomeHeading}>{t("project:welcome.recent")}</h2>
          {shown && shown.length === 0 && <p className={s.muted}>{t("project:welcome.noRecent")}</p>}
          {shown && shown.length > 0 && (
            <ul className={s.recentList}>
              {shown.map((p) => (
                <li key={`${p.storage}:${p.id}`} className={s.recentRow}>
                  <button type="button" className={s.recentOpen} onClick={() => void openRecent(p)}>
                    {p.storage === "opfs" ? <HardDrive size={14} /> : <FolderRoot size={14} />}
                    <span className={s.recentName}>{p.name}</span>
                    <span className={s.recentKind}>
                      {p.storage === "opfs" ? t("project:storage.browser") : t("project:storage.local")}
                    </span>
                  </button>
                  {p.storage === "opfs" && (
                    <IconButton label={t("project:welcome.deleteProject", { name: p.name })} onClick={() => setDeleteTarget(p.id)}>
                      <Trash2 size={13} />
                    </IconButton>
                  )}
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </div>
  );
}
