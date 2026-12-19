import { useEffect, useState } from "react";
import { ANNOUNCE_CLEAR_MS, announce, regionText, subscribeAnnouncements } from "@/lib/announce";

/**
 * Persistent live regions that speak whatever `announce()` is given. The regions exist
 * before anything is announced, which screen readers need in order to notice a change.
 * Mount one in the shell and one inside each modal (the page behind a modal is inert).
 */
export function Announcer() {
  const [polite, setPolite] = useState("");
  const [assertive, setAssertive] = useState("");

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unsubscribe = subscribeAnnouncements((a) => {
      if (a.politeness === "assertive") setAssertive(regionText(a));
      else setPolite(regionText(a));
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        setPolite("");
        setAssertive("");
      }, ANNOUNCE_CLEAR_MS);
    });
    return () => {
      unsubscribe();
      if (timer) clearTimeout(timer);
    };
  }, []);

  return (
    <div className="sr-only">
      <div role="status" aria-live="polite" aria-atomic="true">
        {polite}
      </div>
      <div role="alert" aria-live="assertive" aria-atomic="true">
        {assertive}
      </div>
    </div>
  );
}

/** The announce function, for components; stable across renders. */
export function useAnnounce(): typeof announce {
  return announce;
}
