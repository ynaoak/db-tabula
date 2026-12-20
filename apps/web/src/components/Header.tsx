import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { useShare, useSnapshotActions } from "../hooks/use-header-actions";
import { LG, useMediaQuery } from "../hooks/use-media-query";
import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";
import { DbConnectionDialog } from "./DbConnectionDialog";
import { DialectSelect, ShareButton, SnapshotControls, StatsChip } from "./HeaderControls";
import { ImportDialog } from "./ImportDialog";
import { LangToggle } from "./LangToggle";
import { Logo } from "./Logo";
import { MobileMenu } from "./MobileMenu";
import { OpenMenu } from "./OpenMenu";
import { ParseButton } from "./ParseButton";
import { TemplateLibrary } from "./TemplateLibrary";

function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export function Header() {
  const {
    status,
    dialect,
    schema,
    elapsedMs,
    setDialect,
    parse,
    snapshots,
    currentProjectName,
    lastSavedAt,
    savesRequested,
    savesCompleted,
  } = useSchemaStore();
  const t = useT();
  const wide = useMediaQuery(LG);
  const isParsing = status === "parsing";
  const [showImport, setShowImport] = useState(false);
  const [showTemplates, setShowTemplates] = useState(false);
  const [showConnect, setShowConnect] = useState(false);
  const share = useShare();
  const snapshot = useSnapshotActions();
  const savedLabel = useMemo(
    () => (lastSavedAt ? t.header.lastSaved(formatTime(lastSavedAt)) : null),
    [lastSavedAt, t],
  );

  // Lower-frequency entry points live in the Open menu.
  const openItems = [
    {
      testId: "connect-open",
      label: t.header.connect,
      description: t.header.connectTitle,
      onSelect: () => setShowConnect(true),
    },
    {
      testId: "templates-open",
      label: t.header.templates,
      description: t.header.templatesTitle,
      onSelect: () => setShowTemplates(true),
    },
    {
      testId: "import-open",
      label: t.header.import,
      description: t.header.importTitle,
      onSelect: () => setShowImport(true),
    },
  ];

  return (
    <header
      className="flex flex-nowrap items-center gap-3 px-4 py-2 bg-gray-900 border-b border-gray-800 select-none"
      // Save progress, for whatever must wait on it (see `persistSession`).
      data-saves-requested={savesRequested}
      data-saves-completed={savesCompleted}
    >
      {/* Logo — links back to the landing page. `min-w-0` lets the project
          name truncate instead of forcing the header to wrap. */}
      <div className="flex min-w-0 items-center gap-2 overflow-hidden">
        <Link
          to="/"
          className="flex shrink-0 items-center gap-2 transition-opacity hover:opacity-80"
          title="Back to home"
        >
          <Logo size={24} />
          <span className="font-semibold text-sm tracking-tight text-gray-100 whitespace-nowrap">
            db-tabula
          </span>
        </Link>
        <span className="hidden xl:inline text-xs text-gray-500 font-mono whitespace-nowrap">
          {t.header.studio}
        </span>
        {currentProjectName && (
          <>
            <span className="text-gray-700 text-xs shrink-0">/</span>
            <span
              data-testid="current-project-name"
              className="min-w-0 max-w-[160px] truncate text-xs font-mono text-brand-400"
              title={currentProjectName}
            >
              {currentProjectName}
            </span>
          </>
        )}
      </div>

      {/* Controls.
          Above `lg` these sit in one non-wrapping row. Below it they do not
          fit — the row wants about 800px and a phone gives 390 — so all but
          Parse move behind a hamburger.

          Rendered as one branch or the other rather than hidden with CSS:
          both branches carry the same `data-testid`s, and two copies in the
          DOM would make every one of them ambiguous to a test and announce
          each control twice to a screen reader. */}
      <div className="ml-auto flex shrink-0 flex-nowrap items-center gap-2">
        {wide ? (
          <>
            {schema && (
              // Parse time is a nicety — hidden below 1280px to save space.
              <StatsChip schema={schema} elapsedMs={elapsedMs} timingClassName="hidden xl:inline" />
            )}
            <LangToggle variant="app" />
            <OpenMenu label={t.header.open} items={openItems} />
            <ShareButton copied={share.copied} onClick={share.share} />
            <SnapshotControls
              savedLabel={savedLabel}
              snapshots={snapshots}
              onSave={snapshot.save}
              onAction={snapshot.act}
            />
            <DialectSelect value={dialect} onChange={setDialect} />
            <ParseButton parsing={isParsing} onClick={parse} />
          </>
        ) : (
          <>
            <ParseButton parsing={isParsing} onClick={parse} />
            <MobileMenu label={t.header.menu} testId="app-menu">
              {(closeMenu) => (
                <>
                  <div className="flex flex-wrap items-center gap-2 px-1 pb-1">
                    {/* Timing shown unconditionally here: this subtree only
                        mounts below `lg`, so an `xl:` guard could never match. */}
                    {schema && <StatsChip schema={schema} elapsedMs={elapsedMs} />}
                  </div>
                  <DialectSelect
                    value={dialect}
                    onChange={(d) => {
                      setDialect(d);
                      closeMenu();
                    }}
                  />
                  <div className="flex flex-wrap items-center gap-2">
                    <ShareButton
                      copied={share.copied}
                      onClick={() => {
                        closeMenu();
                        void share.share();
                      }}
                    />
                    <SnapshotControls
                      savedLabel={savedLabel}
                      snapshots={snapshots}
                      onSave={() => {
                        closeMenu();
                        snapshot.save();
                      }}
                      onAction={(action) => {
                        closeMenu();
                        snapshot.act(action);
                      }}
                    />
                  </div>
                  <OpenMenu label={t.header.open} items={openItems} />
                  <div className="mt-1 border-t border-gray-800 px-1 pt-2">
                    <LangToggle variant="app" />
                  </div>
                </>
              )}
            </MobileMenu>
          </>
        )}
      </div>

      {showConnect && <DbConnectionDialog onClose={() => setShowConnect(false)} />}
      {showTemplates && <TemplateLibrary onClose={() => setShowTemplates(false)} />}
      {showImport && <ImportDialog onClose={() => setShowImport(false)} />}

      {snapshot.dialogs}
      {share.dialog}
    </header>
  );
}
