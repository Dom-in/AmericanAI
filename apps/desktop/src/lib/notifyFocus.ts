/**
 * Tells the backend which screen is open, so a desktop notification is not
 * raised for something already on screen (aai-notify `FocusState`), and
 * opens the screen of the last notification when the window regains focus
 * soon after it (src-tauri desk_link.rs `aai://navigate`).
 */
import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { useLocation, useNavigate } from "react-router";
import { hasBackend } from "./api";
import { notifyApi } from "./api-notify";

export const NAVIGATE_EVENT = "aai://navigate";

/** aai-notify `Screen` serde names for a desktop route, with the detail id if any. */
export function screenForPath(pathname: string): { screen: string; id?: string } | null {
  const [, first = "", second] = pathname.split("/");
  const detail = (screen: string) => (second ? { screen, id: decodeURIComponent(second) } : { screen: "home" });
  switch (first) {
    case "":
      return { screen: "home" };
    case "reviews":
      return { screen: "reviews" };
    case "questions":
      return { screen: "questions" };
    case "assistant":
      return { screen: "assistant" };
    case "automations":
      return { screen: "automations" };
    case "connections":
      return { screen: "accounts" };
    case "settings":
      return { screen: "settings" };
    case "budgets":
      return { screen: "budget" };
    case "tasks":
      return second ? detail("task") : null;
    case "agents":
      return second ? detail("run") : null;
    case "planning":
      return second ? detail("planning") : null;
    case "projects":
      return second ? detail("project") : null;
    default:
      return null;
  }
}

/** Only in-app routes are followed. */
export function isAppRoute(route: unknown): route is string {
  return typeof route === "string" && route.startsWith("/") && !route.startsWith("//");
}

export function useNotifyFocus() {
  const { pathname } = useLocation();
  const navigate = useNavigate();

  useEffect(() => {
    if (!hasBackend()) return;
    const at = screenForPath(pathname);
    // An unknown screen clears what the backend thinks is open. A failure
    // only means a notification may show for an open screen.
    notifyApi.focus(at?.screen ?? "none", at?.id ?? null).catch((e: unknown) => console.warn("notify_focus failed", e));
  }, [pathname]);

  useEffect(() => {
    if (!hasBackend()) return;
    let off: (() => void) | undefined;
    let disposed = false;
    void listen<string>(NAVIGATE_EVENT, ({ payload }) => {
      if (isAppRoute(payload)) void navigate(payload);
    }).then((unlisten) => (disposed ? unlisten() : (off = unlisten)));
    return () => {
      disposed = true;
      off?.();
    };
  }, [navigate]);
}
