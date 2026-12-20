/**
 * "Use your Claude account" on the first step. Signing in is the vendor's own,
 * on its website (`VendorSignIn`). When it has just worked the next step opens;
 * when the account was already there, this is a way like the others.
 */
import { UserRound } from "lucide-react";
import { useEffect, useRef } from "react";
import { VendorSignIn } from "@/features/external-agents/VendorSignIn";
import { HelperAppCard } from "@/features/helper-apps/HelperAppCard";
import { t } from "@/lib/i18n";
import type { StartOption } from "./flow";
import { Way } from "./parts";

export interface OwnAccountProps {
  agentId: string;
  /** Names the card while the vendor's app is missing and it has no "Use your account" button. */
  title: string | null;
  /** null until the owner is signed in with their account. */
  option: StartOption | null;
  onUse: (o: StartOption) => void;
}

export function OwnAccount({ agentId, title, option, onUse }: OwnAccountProps) {
  const missing = useRef(option === null);
  const use = useRef(onUse);
  use.current = onUse;
  useEffect(() => {
    if (!missing.current || !option) return;
    missing.current = false;
    use.current(option);
  }, [option]);

  if (option) return <Way icon={UserRound} title={t("vendorSignIn.use", { account: option.display_name })} note={t("firstRun.cost.plan")} onClick={() => onUse(option)} />;
  return (
    <div className="start-account">
      {title && <strong>{title}</strong>}
      <VendorSignIn agentId={agentId} renderInstall={agentId === "claude-code" ? (recheck) => <HelperAppCard appId="claude-code" onReady={recheck} /> : undefined} />
      <p className="start-note">{t("firstRun.cost.plan")}</p>
    </div>
  );
}
