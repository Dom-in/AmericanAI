/**
 * The owner's own Claude and ChatGPT accounts on the Connect an AI page, apart
 * from the ways that need an API key: the ones that are connected, and the
 * first sign-in of each while there is none. Signing in happens on the
 * vendor's website.
 */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { ChatGptSignIn, type OtherWays } from "@/features/chatgpt-sign-in";
import { VendorSignIn } from "@/features/external-agents/VendorSignIn";
import { HelperAppCard } from "@/features/helper-apps/HelperAppCard";
import { vendorSignInApi } from "@/lib/api-vendor-sign-in";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";

const CLAUDE = "claude-code";

/** The Claude sign-in; the same entry as its card's own. */
export function useClaudeSignIn() {
  return useQuery({ queryKey: [...queryKeys.extAgents, "vendor-sign-in", CLAUDE], queryFn: () => vendorSignInApi.get(CLAUDE) });
}

function EmployeesNote() {
  return (
    <p className="vendor-signin-note">
      {t("vendorSignIn.employeesNote")}{" "}
      <Link to="/external-agents" className="link-btn">
        {t("vendorSignIn.employeesChoose")}
      </Link>
    </p>
  );
}

/** The sign-ins that are connected, each with its card. */
export function ConnectedSignIns({ claude, chatgpt, otherWays }: { claude: boolean; chatgpt: boolean; otherWays: OtherWays }) {
  if (!claude && !chatgpt) return null;
  return (
    <ul className="connect-ways">
      {claude && (
        <li className="connect-sign-in">
          <VendorSignIn agentId={CLAUDE} employeesNote={<EmployeesNote />} />
        </li>
      )}
      {chatgpt && (
        <li className="connect-sign-in">
          <ChatGptSignIn otherWays={otherWays} />
        </li>
      )}
    </ul>
  );
}

/** The first sign-in of each, while nothing of it is connected. */
export function SignInCards({ claude = false, chatgpt = false }: { claude?: boolean; chatgpt?: boolean }) {
  const first = useClaudeSignIn();
  return (
    <>
      {!claude && (
        <li className="connect-sign-in">
          {first.data && !first.data.installed && <h3>{t("vendorSignIn.use", { account: first.data.account_name })}</h3>}
          <VendorSignIn agentId={CLAUDE} renderInstall={(recheck) => <HelperAppCard appId={CLAUDE} onReady={recheck} />} employeesNote={<EmployeesNote />} />
        </li>
      )}
      {!chatgpt && (
        <li className="connect-sign-in">
          <ChatGptSignIn />
        </li>
      )}
    </>
  );
}
