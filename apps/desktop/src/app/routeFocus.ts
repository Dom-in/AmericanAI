import { useEffect, useRef } from "react";
import { useLocation } from "react-router";
import { focusProgrammatically } from "@/lib/focusReturn";

const APP_NAME = "AmericanAI";
/** How long to wait for a page that renders its heading after its data arrives. */
const HEADING_WAIT_MS = 1500;

export function documentTitle(heading: string | null | undefined): string {
  const text = heading?.replace(/\s+/g, " ").trim();
  return text ? `${text} · ${APP_NAME}` : APP_NAME;
}

/**
 * True when focus must stay put: the user is typing in the page, or moved within a
 * list-and-detail view marked data-route-focus="keep" (such as the conversation list).
 */
function keepFocus(main: HTMLElement): boolean {
  const active = document.activeElement;
  if (!(active instanceof HTMLElement) || !main.contains(active)) return false;
  if (active.closest('[data-route-focus="keep"]')) return true;
  return active.isContentEditable || active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement || active instanceof HTMLSelectElement;
}

/**
 * On navigation: name the window after the page and move focus to the page heading,
 * so screen-reader users hear where they arrived and keyboard users start in the content.
 * The first render only sets the title; focus at startup stays where the app put it.
 */
export function useRouteFocus(mainId = "main") {
  const { pathname } = useLocation();
  const first = useRef(true);

  useEffect(() => {
    const main = document.getElementById(mainId);
    if (!main) return;
    const moveFocus = !first.current;
    first.current = false;

    const settle = (heading: HTMLElement | null) => {
      document.title = documentTitle(heading?.textContent);
      if (!moveFocus || keepFocus(main)) return;
      focusProgrammatically(heading ?? main);
    };

    const find = () => main.querySelector<HTMLElement>("h1");
    const now = find();
    if (now) {
      const frame = requestAnimationFrame(() => settle(find()));
      return () => cancelAnimationFrame(frame);
    }
    const observer = new MutationObserver(() => {
      const heading = find();
      if (!heading) return;
      observer.disconnect();
      clearTimeout(timer);
      settle(heading);
    });
    observer.observe(main, { childList: true, subtree: true });
    const timer = setTimeout(() => {
      observer.disconnect();
      settle(null);
    }, HEADING_WAIT_MS);
    return () => {
      observer.disconnect();
      clearTimeout(timer);
    };
  }, [pathname, mainId]);
}
