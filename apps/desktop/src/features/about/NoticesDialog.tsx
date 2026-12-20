import { useQuery } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import { useMemo, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { EmptyState, ErrorState, Skeleton } from "@/components/ui";
import { plural, t } from "@/lib/i18n";
import { filterPackages, loadNotices, type NoticePackage, type Notices } from "./notices";

/** Licences of the software AmericanAI is built with, from the file inside the app. */
export function NoticesDialog({ logoRules, onClose }: { logoRules: string; onClose: () => void }) {
  const notices = useQuery({ queryKey: ["about", "notices"], queryFn: loadNotices, staleTime: Infinity });
  return (
    <Dialog open size="lg" onClose={onClose} title={t("about.notices")} description={t("about.noticesLead")}>
      {notices.error ? (
        <ErrorState compact error={notices.error} title={t("about.loadFailed")} onRetry={() => void notices.refetch()} />
      ) : notices.data === undefined ? (
        <Skeleton lines={6} />
      ) : (
        <NoticesView notices={notices.data} logoRules={logoRules} />
      )}
    </Dialog>
  );
}

export function NoticesView({ notices, logoRules }: { notices: Notices | null; logoRules: string }) {
  const [query, setQuery] = useState("");
  const shown = useMemo(() => filterPackages(notices?.packages ?? [], query), [notices, query]);
  return (
    <div className="stack">
      <section>
        <h3 className="about-heading">{t("about.notCovered")}</h3>
        <ul className="about-facts">
          <li>
            {t("about.logos")}{" "}
            <a href={logoRules} target="_blank" rel="noreferrer noopener" aria-label={t("about.opensBrowser", { label: t("about.logosRules") })}>
              {t("about.logosRules")}
            </a>
          </li>
          <li>{t("about.nameLogo")}</li>
          <li>{t("about.fontsIcons")}</li>
          <li>{t("about.webview")}</li>
        </ul>
      </section>
      {notices === null ? (
        <EmptyState compact title={t("about.missing")}>
          {t("about.missingBody", { command: "pnpm notices" })}
        </EmptyState>
      ) : (
        <section className="stack">
          <div className="toolbar">
            <input className="input about-search" type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("about.search")} aria-label={t("about.search")} />
            <span className="muted num" role="status">
              {plural("about.packages", shown.length)}
            </span>
          </div>
          {shown.length === 0 ? (
            <p className="muted">{t("about.noMatch", { query: query.trim() })}</p>
          ) : (
            <ul className="about-packages">
              {shown.map((p) => (
                <PackageRow key={`${p.from} ${p.name} ${p.version}`} pkg={p} texts={notices.texts} />
              ))}
            </ul>
          )}
        </section>
      )}
    </div>
  );
}

/** The text is put on the page only while the row is open: all of them together are about 1 MB. */
function PackageRow({ pkg, texts }: { pkg: NoticePackage; texts: readonly string[] }) {
  const [open, setOpen] = useState(false);
  return (
    <li>
      <details onToggle={(e) => setOpen(e.currentTarget.open)}>
        <summary>
          <ChevronRight size={14} aria-hidden className="about-package-mark" />
          <span className="about-package-name">
            {pkg.name} <span className="muted num">{pkg.version}</span>
          </span>
          <span className="muted">{pkg.licence}</span>
        </summary>
        {open && (
          <div className="about-package">
            {pkg.authors.length > 0 && <p className="muted">{pkg.authors.join(", ")}</p>}
            {pkg.use && <p>{t("about.usedUnder", { licence: pkg.use })}</p>}
            {pkg.standard && <p>{t("about.standardText")}</p>}
            <p>
              <a href={pkg.url} target="_blank" rel="noreferrer noopener" title={pkg.url} aria-label={t("about.opensBrowser", { label: t("about.packagePage") })}>
                {t("about.packagePage")}
              </a>
            </p>
            {pkg.texts.map((i) => (
              <pre key={i} className="about-text selectable" lang="en">
                {texts[i]}
              </pre>
            ))}
          </div>
        )}
      </details>
    </li>
  );
}
