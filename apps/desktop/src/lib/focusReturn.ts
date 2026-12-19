/**
 * Focus return for overlays (dialogs, the command palette, popovers).
 * Call `captureFocus()` when the overlay opens; call the function it returns when the
 * overlay closes or unmounts. Focus goes back to the opener, or, when the opener is gone
 * (its row was deleted), to the page heading, so keyboard users do not restart at the top.
 */

interface Focusable {
  focus(options?: FocusOptions): void;
  isConnected: boolean;
  hasAttribute?(name: string): boolean;
  setAttribute?(name: string, value: string): void;
  removeAttribute?(name: string): void;
  addEventListener?(type: "blur", listener: () => void, options: { once: true }): void;
}

export interface FocusDocument {
  activeElement: unknown;
  body: unknown;
  querySelector(selector: string): unknown;
}

/** Where focus goes when the opener no longer exists: the page heading, else the main region. */
export const FOCUS_FALLBACK_SELECTORS = ["#main h1", "#main"] as const;

function isFocusable(value: unknown): value is Focusable {
  return value != null && typeof (value as Focusable).focus === "function";
}

/**
 * Focuses an element that is not normally focusable (a heading, the main region).
 * A temporary tabindex is removed again on blur, so later clicks inside do not focus it.
 */
export function focusProgrammatically(el: HTMLElement): void {
  if (!el.hasAttribute("tabindex")) {
    el.setAttribute("tabindex", "-1");
    el.addEventListener("blur", () => el.removeAttribute("tabindex"), { once: true });
  }
  el.focus({ preventScroll: true });
}

export function captureFocus(doc: FocusDocument = document): () => void {
  const opener = doc.activeElement;
  return () => {
    if (isFocusable(opener) && opener !== doc.body && opener.isConnected) {
      opener.focus({ preventScroll: true });
      if (doc.activeElement === opener) return;
    }
    for (const selector of FOCUS_FALLBACK_SELECTORS) {
      const target = doc.querySelector(selector);
      if (!isFocusable(target) || !target.isConnected) continue;
      // A temporary tabindex, removed on blur, so later clicks inside do not focus the region.
      if (target.hasAttribute && !target.hasAttribute("tabindex")) {
        target.setAttribute?.("tabindex", "-1");
        target.addEventListener?.("blur", () => target.removeAttribute?.("tabindex"), { once: true });
      }
      target.focus({ preventScroll: true });
      if (doc.activeElement === target) return;
    }
  };
}
