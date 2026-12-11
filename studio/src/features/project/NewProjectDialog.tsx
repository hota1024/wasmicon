// The New Project dialog: app name, language, default board and where the project is stored.

import { Radio } from "@base-ui/react/radio";
import { RadioGroup } from "@base-ui/react/radio-group";
import { FolderOpen } from "lucide-react";
import { type ReactNode, useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { boardLabel, wiringBoards } from "../../core/boards";
import { Button, Dialog, Select, inputClass } from "../../ui/primitives";
import { type Location, createProject, projectExists } from "./actions";
import { hasFsa, pickDirectory } from "./fsa";
import { scaffoldBoards, validateAppName } from "./scaffold";
import { useProjectUi } from "./store";
import s from "./project.module.css";

/** Select values cannot be empty, so "no default board" has its own value. */
const NO_BOARD = "-";

function RadioOption({ value, disabled, label, hint }: { value: string; disabled?: boolean; label: string; hint?: ReactNode }) {
  return (
    <label className={s.radioLabel} data-disabled={disabled || undefined}>
      <Radio.Root value={value} disabled={disabled} className={s.radio}>
        <Radio.Indicator className={s.radioIndicator} />
      </Radio.Root>
      <span className={s.radioText}>
        <span>{label}</span>
        {hint && <span className={s.hint}>{hint}</span>}
      </span>
    </label>
  );
}

export function NewProjectDialog() {
  const { t } = useTranslation();
  const open = useProjectUi((st) => st.newOpen);
  const setOpen = useProjectUi((st) => st.setNewOpen);
  const nameId = useId();
  const fsa = hasFsa();

  const [name, setName] = useState("my-app");
  const [board, setBoard] = useState<string>(NO_BOARD);
  const [where, setWhere] = useState<"opfs" | "local">("opfs");
  const [parent, setParent] = useState<FileSystemDirectoryHandle | null>(null);
  const [exists, setExists] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  // A fresh form each time the dialog opens.
  useEffect(() => {
    if (!open) return;
    setName("my-app");
    setBoard(NO_BOARD);
    setWhere("opfs");
    setParent(null);
    setFailure(null);
    setBusy(false);
  }, [open]);

  const nameError = validateAppName(name);
  const shownName = nameError ? t("project:newProject.nameToken") : name;
  const location: Location | null = where === "opfs" ? { kind: "opfs" } : parent ? { kind: "local", parent } : null;

  useEffect(() => {
    let live = true;
    setExists(false);
    if (!open || nameError || !location) return;
    void projectExists(name, location).then((e) => live && setExists(e));
    return () => {
      live = false;
    };
    // `location` is rebuilt each render; its parts are the real inputs.
  }, [open, name, nameError, where, parent]);

  const message = nameError ? t(`project:newProject.nameError.${nameError}`) : exists ? t("project:newProject.nameError.exists") : null;
  const canCreate = !busy && !nameError && !exists && location !== null;
  const scaffolded = new Set(scaffoldBoards());

  const create = async () => {
    if (!canCreate || !location) return;
    setBusy(true);
    setFailure(null);
    try {
      await createProject(name, board === NO_BOARD ? null : board, location);
      setOpen(false);
    } catch (e) {
      setFailure(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const choose = async () => {
    try {
      const h = await pickDirectory();
      if (h) setParent(h);
    } catch (e) {
      setFailure(e instanceof Error ? e.message : String(e));
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !busy && setOpen(o)}
      title={t("project:newProject.title")}
      description={t("project:newProject.description")}
      footer={
        <>
          <Button variant="ghost" onClick={() => setOpen(false)} disabled={busy}>
            {t("project:action.cancel")}
          </Button>
          <Button variant="primary" onClick={() => void create()} disabled={!canCreate}>
            {busy ? t("project:newProject.creating") : t("project:newProject.create")}
          </Button>
        </>
      }
    >
      <form
        className={s.form}
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <div className={s.field}>
          <label className={s.label} htmlFor={nameId}>
            {t("project:newProject.name")}
          </label>
          <input
            id={nameId}
            className={inputClass}
            value={name}
            autoFocus
            spellCheck={false}
            autoComplete="off"
            aria-invalid={message !== null}
            onChange={(e) => setName(e.target.value)}
          />
          {message ? <span className={s.error}>{message}</span> : <span className={s.hint}>{t("project:newProject.nameHint")}</span>}
        </div>

        <div className={s.field}>
          <span className={s.label}>{t("project:newProject.language")}</span>
          <RadioGroup value="as" className={s.radioGroup} aria-label={t("project:newProject.language")}>
            <RadioOption value="as" label={t("project:newProject.assemblyScript")} />
            <RadioOption value="rust" disabled label={t("project:newProject.rust")} hint={t("project:newProject.rustHint")} />
          </RadioGroup>
        </div>

        <div className={s.field}>
          <span className={s.label}>{t("project:newProject.board")}</span>
          <Select
            ariaLabel={t("project:newProject.board")}
            value={board}
            onChange={setBoard}
            options={[
              { value: NO_BOARD, label: t("project:newProject.noBoard") },
              ...wiringBoards.filter((b) => scaffolded.has(b.name)).map((b) => ({ value: b.name, label: boardLabel(b.name), hint: b.name })),
            ]}
          />
          <span className={s.hint}>{t("project:newProject.boardHint")}</span>
        </div>

        <div className={s.field}>
          <span className={s.label}>{t("project:newProject.location")}</span>
          <RadioGroup
            value={where}
            onValueChange={(v) => setWhere(v === "local" ? "local" : "opfs")}
            className={s.radioGroup}
            aria-label={t("project:newProject.location")}
          >
            <RadioOption
              value="opfs"
              label={t("project:storage.browser")}
              hint={t("project:newProject.browserHint", { name: shownName })}
            />
            {fsa && <RadioOption value="local" label={t("project:storage.local")} hint={t("project:newProject.localHint")} />}
          </RadioGroup>
          {where === "local" && (
            <div className={s.folderRow}>
              <Button onClick={() => void choose()} disabled={busy}>
                <FolderOpen size={14} />
                {parent ? t("project:newProject.changeFolder") : t("project:newProject.chooseFolder")}
              </Button>
              <span className={parent ? s.hint : s.error}>
                {parent
                  ? t("project:newProject.folderChosen", { folder: parent.name, name: shownName })
                  : t("project:newProject.folderRequired")}
              </span>
            </div>
          )}
          {!fsa && <span className={s.hint}>{t("project:newProject.noFsa")}</span>}
        </div>

        {failure && <span className={s.error}>{t("project:error.create", { message: failure })}</span>}
      </form>
    </Dialog>
  );
}
