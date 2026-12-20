import { type ReactNode, useState } from "react";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { PromptDialog } from "../components/PromptDialog";
import { useT } from "../i18n";
import { buildShareUrl } from "../lib/share";
import { useSchemaStore } from "../stores/use-schema-store";

/**
 * Share: copy a link that carries the source. Where the clipboard is refused
 * (an insecure origin, a denied permission) the link is shown to copy by
 * hand instead — `dialog` is that prompt, to render wherever the caller likes.
 */
export function useShare(): { copied: boolean; share: () => Promise<void>; dialog: ReactNode } {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const [manualUrl, setManualUrl] = useState<string | null>(null);

  const share = async () => {
    const { inputSql, dialect } = useSchemaStore.getState();
    const url = await buildShareUrl(
      { v: 1, sql: inputSql, dialect },
      window.location.origin,
      window.location.pathname,
    );
    try {
      await navigator.clipboard.writeText(url);
    } catch {
      setManualUrl(url);
      return;
    }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1500);
  };

  const dialog = manualUrl && (
    <PromptDialog
      title={t.header.shareTitle}
      label={t.header.shareCopyManual}
      defaultValue={manualUrl}
      confirmLabel={t.common.confirm}
      onConfirm={() => setManualUrl(null)}
      onCancel={() => setManualUrl(null)}
    />
  );
  return { copied, share, dialog };
}

/**
 * Snapshots: save the session under a name (asked for in a prompt), and load
 * or delete one from the `load:<name>` / `del:<name>` select — deleting only
 * after a confirmation. `dialogs` holds the prompt and the confirmation.
 */
export function useSnapshotActions(): {
  save: () => void;
  act: (value: string) => void;
  dialogs: ReactNode;
} {
  const t = useT();
  const currentProjectName = useSchemaStore((s) => s.currentProjectName);
  const [naming, setNaming] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<string | null>(null);

  const act = (value: string) => {
    if (value.startsWith("load:")) useSchemaStore.getState().loadSnapshotByName(value.slice(5));
    else if (value.startsWith("del:")) setDeleteTarget(value.slice(4));
  };

  const dialogs = (
    <>
      {naming && (
        <PromptDialog
          title={t.header.saveTitle}
          label={t.header.savePrompt}
          defaultValue={currentProjectName ?? ""}
          onConfirm={(name) => {
            setNaming(false);
            if (name.trim()) useSchemaStore.getState().saveSnapshotAs(name.trim());
          }}
          onCancel={() => setNaming(false)}
        />
      )}
      {deleteTarget && (
        <ConfirmDialog
          title={t.header.deleteConfirmTitle}
          body={t.header.deleteConfirm(deleteTarget)}
          danger
          onConfirm={() => {
            useSchemaStore.getState().removeSnapshot(deleteTarget);
            setDeleteTarget(null);
          }}
          onCancel={() => setDeleteTarget(null)}
        />
      )}
    </>
  );
  return { save: () => setNaming(true), act, dialogs };
}
