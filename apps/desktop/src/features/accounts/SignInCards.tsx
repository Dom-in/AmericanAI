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
import { vendorSignInApi, type VendorSignInView } from "@/lib/api-vendor-sign-in";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";

export const CLAUDE = "claude-code";

/** Every Claude account: the one Claude Code itself uses here, then the ones added in the app. */
export function useClaudeAccounts() {
  return useQuery({ queryKey: [...queryKeys.extAgents, "vendor-accounts", CLAUDE], queryFn: () => vendorSignInApi.accounts(CLAUDE), refetchOnWindowFocus: "always" });
}

function EmployeesNote({ usedBy }: { usedBy: string[] }) {
  return (
    <p className="vendor-signin-note">
      {usedBy.length > 0 ? t("vendorSignIn.usedBy", { names: usedBy.join(", ") }) : t("vendorSignIn.employeesNote")}{" "}
      <Link to="/external-agents" className="link-btn">
        {t("vendorSignIn.employeesChoose")}
      </Link>
    </p>
  );
}

/** What is connected: a card for each Claude account, and the one ChatGPT card. */
export function ConnectedSignIns({ claude, chatgpt, otherWays }: { claude: VendorSignInView[]; chatgpt: boolean; otherWays: OtherWays }) {
  if (claude.length === 0 && !chatgpt) return null;
  return (
    <ul className="connect-ways">
      {claude.map((v) => (
        <li key={v.agent_id} className="connect-sign-in">
          <VendorSignIn agentId={v.agent_id} oneOfSeveral={claude.length > 1} employeesNote={<EmployeesNote usedBy={v.used_by} />} />
        </li>
      ))}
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
  // The same entry as the card's own.
  const first = useQuery({ queryKey: [...queryKeys.extAgents, "vendor-sign-in", CLAUDE], queryFn: () => vendorSignInApi.get(CLAUDE) });
  return (
    <>
      {!claude && (
        <li className="connect-sign-in">
          {first.data && !first.data.installed && <h3>{t("vendorSignIn.use", { account: first.data.account_name })}</h3>}
          <VendorSignIn agentId={CLAUDE} renderInstall={(recheck) => <HelperAppCard appId={CLAUDE} onReady={recheck} />} employeesNote={<EmployeesNote usedBy={[]} />} />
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
