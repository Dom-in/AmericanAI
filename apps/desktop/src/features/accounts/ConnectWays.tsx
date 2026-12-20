import { Gift, KeyRound, Monitor, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { useNavigate } from "react-router";
import { Button, Section } from "@/components/ui";
import { t } from "@/lib/i18n";
import { SignInCards } from "./SignInCards";

interface WaysProps {
  /** The owner already has at least one account, so these are further ways, not the first step. */
  connected: boolean;
  onEnterKey: () => void;
  onFreeKey: () => void;
  onPractice: () => void;
}

/** The ways to connect an AI, easiest first, each with what it costs and one button. */
export function ConnectWays({ connected, onEnterKey, onFreeKey, onPractice }: WaysProps) {
  const navigate = useNavigate();
  return (
    <Section title={connected ? t("connectAi.waysMore") : t("connectAi.ways")}>
      <ul className="connect-ways">
        <SignInCards connected={connected} />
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

function Way({ icon: Icon, title, children, action }: { icon: LucideIcon; title: string; children: ReactNode; action: ReactNode }) {
  return (
    <li className="connect-way">
      <span className="connect-way-icon" aria-hidden>
        <Icon size={18} />
      </span>
      <div className="connect-way-text">
        <h3>{title}</h3>
        <p>{children}</p>
      </div>
      {action}
    </li>
  );
}
