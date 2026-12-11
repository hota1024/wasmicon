// The project feature's global dialogs, mounted once by the workbench so commands can open them from anywhere.

import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button, Dialog } from "../../ui/primitives";
import { deleteOpfsProject } from "./actions";
import { NewProjectDialog } from "./NewProjectDialog";
import { useProjectUi } from "./store";

function DeleteProjectDialog() {
  const { t } = useTranslation();
  const target = useProjectUi((st) => st.deleteTarget);
  const setTarget = useProjectUi((st) => st.setDeleteTarget);
  const showError = useProjectUi((st) => st.showError);
  const [busy, setBusy] = useState(false);

  const confirm = async () => {
    if (!target) return;
    setBusy(true);
    try {
      await deleteOpfsProject(target);
      setTarget(null);
    } catch (e) {
      setTarget(null);
      showError({ key: "error.op", args: { message: e instanceof Error ? e.message : String(e) } });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={target !== null}
      onOpenChange={(o) => !o && !busy && setTarget(null)}
      title={t("project:deleteProject.title", { name: target ?? "" })}
      description={t("project:deleteProject.body")}
      footer={
        <>
          <Button variant="ghost" onClick={() => setTarget(null)} disabled={busy}>
            {t("project:action.cancel")}
          </Button>
          <Button variant="danger" onClick={() => void confirm()} disabled={busy}>
            {t("project:action.delete")}
          </Button>
        </>
      }
    />
  );
}

function ErrorDialog() {
  const { t } = useTranslation();
  const error = useProjectUi((st) => st.error);
  const showError = useProjectUi((st) => st.showError);
  return (
    <Dialog
      open={error !== null}
      onOpenChange={(o) => !o && showError(null)}
      title={t("project:error.title")}
      description={error ? t(`project:${error.key}`, error.args ?? {}) : ""}
      footer={
        <Button variant="primary" onClick={() => showError(null)}>
          {t("project:action.ok")}
        </Button>
      }
    />
  );
}

export function ProjectDialogs() {
  return (
    <>
      <NewProjectDialog />
      <DeleteProjectDialog />
      <ErrorDialog />
    </>
  );
}
