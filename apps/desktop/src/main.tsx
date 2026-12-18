import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { HashRouter } from "react-router";
import { App } from "@/app/App";
import { applyAppearance, readCachedAppearance } from "@/app/appearance";
import { createQueryClient } from "@/lib/queries";
import "@/styles/tokens.css";
import "@/styles/base.css";
import "@/styles/components.css";
import "@/styles/shell.css";
import "@/styles/features.css";
import "@/styles/work.css";
import "@/styles/operations.css";

// Paint with the last known theme immediately; the stored preferences follow once the backend answers.
applyAppearance(readCachedAppearance());

const root = document.getElementById("root");
if (!root) throw new Error("index.html is missing #root");

createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={createQueryClient()}>
      <HashRouter>
        <App />
      </HashRouter>
    </QueryClientProvider>
  </StrictMode>,
);
