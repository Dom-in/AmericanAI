import { Gift, KeyRound, Monitor } from "lucide-react";
import { useNavigate } from "react-router";
import { Button, Section } from "@/components/ui";
import { t } from "@/lib/i18n";
import { AnotherChatGpt, AnotherClaude } from "./AnotherAccount";
import { SignInCards } from "./SignInCards";
import { Way } from "./Way";

interface WaysProps {
  /** The owner already has at least one account, so these are further ways, not the first step. */
  connected: boolean;
  /** The Claude account of this computer is listed above, so its first sign-in is left out. */
  claude?: boolean;
  /** Any Claude account is listed above: offer one more. */
  anotherClaude?: boolean;
  /** A ChatGPT account is listed above, so the first sign-in is left out. */
  chatgpt?: boolean;
  /** Offer one more ChatGPT account. Not while a plan is at its limit. */
  anotherChatgpt?: boolean;
  onEnterKey: () => void;
  onFreeKey: () => void;
  onPractice: () => void;
}

/** The ways to connect an AI, easiest first, each with what it costs and one button. */
export function ConnectWays({ connected, claude = false, anotherClaude = false, chatgpt = false, anotherChatgpt = false, onEnterKey, onFreeKey, onPractice }: WaysProps) {
  const navigate = useNavigate();
  return (
    <Section title={connected ? t("connectAi.waysMore") : t("connectAi.ways")}>
      <ul className="connect-ways">
        <SignInCards claude={claude} chatgpt={chatgpt} />
        {anotherClaude && <AnotherClaude />}
        {anotherChatgpt && <AnotherChatGpt />}
        <Way icon={Monitor} title={t("connectAi.localTitle")} action={<Button onClick={() => navigate("/local")}>{t("connectAi.localAction")}</Button>}>
          {t("connectAi.localBody")}
        </Way>
        <Way
          icon={KeyRound}
          title={t("connectAi.keyTitle")}
          action={
            <Button variant={connected ? "secondary" : "primary"} onClick={onEnterKey}>
              {t("connectAi.keyAction")}
            </Button>
          }
        >
          {t("connectAi.keyBody")}
        </Way>
        <Way icon={Gift} title={t("connectAi.freeTitle")} action={<Button onClick={onFreeKey}>{t("connectAi.freeAction")}</Button>}>
          {t("connectAi.freeBody")}
        </Way>
      </ul>
      <p className="connect-foot">{t("accounts.subscriptionNote")}</p>
      {!connected && (
        <p className="connect-foot">
          {t("connectAi.practiceBody")}{" "}
          <button type="button" className="link-btn" onClick={onPractice}>
            {t("connectAi.practiceAction")}
          </button>
        </p>
      )}
    </Section>
  );
}
