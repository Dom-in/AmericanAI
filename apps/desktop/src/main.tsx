import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { HashRouter } from "react-router";
import { App } from "@/app/App";
import { applyAppearance, initComfort, readCachedAppearance } from "@/app/appearance";
import { initDisplay } from "@/app/display";
import { StartupSignals } from "@/features/recovery/StartupSignals";
import { blockStrayFileDrops } from "@/lib/attachments";
import { initLocale } from "@/lib/i18n";
import { createQueryClient } from "@/lib/queries";
import "@/styles/tokens.css";
import "@/styles/base.css";
import "@/styles/components.css";
import "@/styles/primitives.css";
import "@/styles/shell.css";
import "@/styles/features.css";
import "@/styles/work.css";
import "@/styles/operations.css";
import "@/styles/teammap.css";
import "@/styles/today.css";
import "@/styles/home.css";

// Paint with the last known theme immediately; the stored preferences follow once the backend answers.
applyAppearance(readCachedAppearance());
initDisplay();
initComfort();
blockStrayFileDrops();

const root = document.getElementById("root");
if (!root) throw new Error("index.html is missing #root");

// Load the chosen language before the first paint so the app never flashes English first.
// initLocale never rejects: a language that cannot load falls back to English.
void initLocale().then(() => {
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={createQueryClient()}>
        <HashRouter>
          <App />
          <StartupSignals />
        </HashRouter>
      </QueryClientProvider>
    </StrictMode>,
  );
});
