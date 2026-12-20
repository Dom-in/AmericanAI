/**
 * Entry of the recovery window. It shares the design tokens and basic controls with the app but
 * none of its screens, state or routes, so a fault in those cannot stop it from opening.
 */
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { applyAppearance, readCachedAppearance } from "@/app/appearance";
import { Toasts } from "@/components/Toasts";
import { initLocale } from "@/lib/i18n";
import { RecoveryScreen } from "./RecoveryScreen";
import "@/styles/tokens.css";
import "@/styles/base.css";
import "@/styles/components.css";
import "@/styles/primitives.css";
import "./recovery.css";

applyAppearance(readCachedAppearance());

const root = document.getElementById("root");
if (!root) throw new Error("recovery.html is missing #root");

// initLocale never rejects: a language that cannot load falls back to English.
void initLocale().then(() => {
  createRoot(root).render(
    <StrictMode>
      <RecoveryScreen />
      <Toasts />
    </StrictMode>,
  );
});
