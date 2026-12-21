/**
 * "Use an account you already have" on the Connect an AI page: the owner's own
 * Claude and ChatGPT plans, apart from the ways that need an API key. Signing
 * in happens on the vendor's website.
 */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { ChatGptSignIn } from "@/features/chatgpt-sign-in";
import { VendorSignIn } from "@/features/external-agents/VendorSignIn";
import { HelperAppCard } from "@/features/helper-apps/HelperAppCard";
import { vendorSignInApi } from "@/lib/api-vendor-sign-in";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";

const CLAUDE = "claude-code";

export function SignInCards() {
  // The same entry as the card's own.
  const claude = useQuery({ queryKey: [...queryKeys.extAgents, "vendor-sign-in", CLAUDE], queryFn: () => vendorSignInApi.get(CLAUDE) });
  return (
    <>
      <li className="connect-sign-in">
        {claude.data && !claude.data.installed && <h3>{t("vendorSignIn.use", { account: claude.data.account_name })}</h3>}
        <VendorSignIn
          agentId={CLAUDE}
          renderInstall={(recheck) => <HelperAppCard appId={CLAUDE} onReady={recheck} />}
          employeesNote={
            <p className="vendor-signin-note">
              {t("vendorSignIn.employeesNote")}{" "}
              <Link to="/external-agents" className="link-btn">
                {t("vendorSignIn.employeesChoose")}
              </Link>
            </p>
          }
        />
      </li>
      <li className="connect-sign-in">
        <ChatGptSignIn />
      </li>
    </>
  );
}
