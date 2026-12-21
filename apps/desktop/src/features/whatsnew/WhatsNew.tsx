import { ExternalLink } from "lucide-react";
import { useEffect, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import { t } from "@/lib/i18n";
import { usePreferenceState, useSystemInfo } from "@/lib/queries";
import { NOTHING_SEEN, closeWhatsNew, whatsNewStep, type Screen } from "./logic";
import { highlightsFor, releaseNotesUrl } from "./notes";
import "./whatsnew.css";

const hasHighlights = (version: string) => highlightsFor(version) !== null;

/**
 * Shows "What's new" once after an update. Mount only while signed in; `screen`
 * says whether the first-run setup is on screen (then it only stores the version).
 */
export function WhatsNewHost({ screen }: { screen: Screen }) {
  const system = useSystemInfo();
  const { preferences, update, loaded } = usePreferenceState();
  const [seen, setSeen] = useState(NOTHING_SEEN);
  const current = system.data?.app_version ?? null;
  const step = loaded && current ? whatsNewStep({ current, lastSeen: preferences.last_seen_version ?? null, screen, hasHighlights }, seen) : null;
  const save = step?.save ?? null;

  useEffect(() => {
    if (!save) return;
    setSeen((s) => ({ ...s, saved: save }));
    update({ last_seen_version: save });
  }, [save, update]);

  const highlights = current ? highlightsFor(current) : null;
  if (!step?.show || !current || !highlights) return null;
  return (
    <WhatsNewView
      version={current}
      highlights={highlights}
      onClose={() => {
        setSeen(closeWhatsNew(current));
        update({ last_seen_version: current });
      }}
    />
  );
}

/** The popup itself: pure, so it renders without a backend. `highlights` are i18n keys. */
export function WhatsNewView({ version, highlights, onClose }: { version: string; highlights: readonly string[]; onClose: () => void }) {
  const notes = t("whatsNew.fullNotes");
  return (
    <Dialog
      open
      size="sm"
      onClose={onClose}
      title={t("whatsNew.title", { version })}
      description={t("whatsNew.lead")}
      footer={
        <>
          <a className="btn btn-ghost dialog-foot-spread" href={releaseNotesUrl(version)} target="_blank" rel="noreferrer noopener" aria-label={t("about.opensBrowser", { label: notes })}>
            <ExternalLink size={14} aria-hidden />
            <span>{notes}</span>
          </a>
          <Button variant="primary" onClick={onClose} data-autofocus>
            {t("whatsNew.gotIt")}
          </Button>
        </>
      }
    >
      <ul className="whatsnew-list">
        {highlights.map((key) => (
          <li key={key}>{t(key)}</li>
        ))}
      </ul>
    </Dialog>
  );
}
