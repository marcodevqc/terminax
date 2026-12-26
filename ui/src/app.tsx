import { useEffect } from "react";
import { LogDialog } from "@/terminal/log-dialog";
import { startEdits } from "@/files/edits";
import { EditChanged } from "@/files/edit-strip";
import { startRules } from "@/highlights/store";
import { TriggerAsk } from "@/highlights/rules-panel";
import { TooltipProvider } from "@/components/ui/tooltip";
import { useStore } from "@/store";
import { TitleBar } from "@/workspace/title-bar";
import { Workspace } from "@/workspace/workspace";
import { StatusBar } from "@/workspace/status-bar";
import { Settings } from "@/settings/settings";
import { useShortcuts } from "@/workspace/shortcuts";
import { VaultView } from "@/vault/vault-view";
import { useAutoLock } from "@/vault/use-auto-lock";
import { Sidebar } from "@/profiles/sidebar";
import { CommandPalette } from "@/workspace/command-palette";
import { ImportDialog } from "@/profiles/import-dialog";
import { QuickConnect } from "@/profiles/quick-connect";
import { SnippetBar } from "@/snippets/button-bar";
import { ComposePane } from "@/workspace/compose-pane";
import { SnippetEditor, SnippetRun } from "@/snippets/snippet-dialogs";
import { startSnippets } from "@/snippets/store";
import { startWorkspace } from "@/workspace/persist";
import { TransferDrawer } from "@/files/transfer-drawer";
import { useFiles } from "@/files/store";
import { CloseGuard, useDesktopDrop } from "@/files/window";

export function App() {
  const ready = useStore((s) => s.ready);
  const tabs = useStore((s) => s.tabs);
  const activeTab = useStore((s) => s.activeTab);
  useShortcuts();
  useAutoLock();

  const density = useStore((s) => s.config.appearance.density);
  const sidebar = useStore((s) => s.sidebar);

  useEffect(() => {
    startWorkspace();
    startSnippets();
    startRules();
    startEdits();
    void useStore
      .getState()
      .init()
      .then(() => useFiles.getState().subscribe());
  }, []);
  useDesktopDrop();

  useEffect(() => {
    document.documentElement.dataset.density = density;
  }, [density]);

  if (!ready) return <div className="h-full bg-background" aria-busy="true" />;

  return (
    <TooltipProvider delayDuration={900}>
      <div className="grid h-full grid-rows-[var(--h-titlebar)_minmax(0,1fr)_var(--h-statusbar)] bg-background text-foreground">
        <TitleBar />
        <div className="flex min-h-0">
          {sidebar && <Sidebar />}
          <main className="flex min-h-0 min-w-0 flex-1 flex-col">
            <SnippetBar />
            <div className="relative min-h-0 flex-1">
              <TransferDrawer />
              {tabs.map((t) => (
                <section
                  key={t.id}
                  id={`tabpanel-${t.id}`}
                  role="tabpanel"
                  aria-labelledby={`tab-${t.id}`}
                  hidden={t.id !== activeTab}
                  className="absolute inset-0"
                >
                  {t.kind === "terminal" ? (
                    <Workspace tab={t} visible={t.id === activeTab} />
                  ) : t.kind === "vault" ? (
                    <VaultView />
                  ) : (
                    <Settings />
                  )}
                </section>
              ))}
            </div>
            <ComposePane />
          </main>
        </div>
        <StatusBar />
      </div>
      <CommandPalette />
      <ImportDialog />
      <QuickConnect />
      <SnippetRun />
      <SnippetEditor />
      <TriggerAsk />
      <EditChanged />
      <LogDialog />
      <CloseGuard />
    </TooltipProvider>
  );
}
