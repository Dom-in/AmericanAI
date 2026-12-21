/** The one line that offers the checklist where somebody may want it. It never opens by itself. */
import { Link } from "react-router";
import { useT } from "@/lib/i18n";
import { GUIDE_PATH } from "./logic";

export function GuideLink({ intro }: { intro?: string }) {
  const t = useT();
  return (
    <p className="muted">
      {intro && `${intro} `}
      <Link to={GUIDE_PATH}>{t("prGuide.link")}</Link>
    </p>
  );
}
