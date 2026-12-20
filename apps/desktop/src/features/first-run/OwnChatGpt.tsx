/**
 * "Use your ChatGPT plan" on the first step. Signing in happens on OpenAI's
 * website (`ChatGptSignIn`), which also says whether the plan works here.
 * After a sign-in from here the next step opens; a plan that was already
 * connected is a way like the others.
 */
import { UserRound } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ChatGptSignIn } from "@/features/chatgpt-sign-in";
import { t } from "@/lib/i18n";
import type { StartOption } from "./flow";
import { Way } from "./parts";

export interface OwnChatGptProps {
  /** null until the plan is connected and OpenAI listed a model for it. */
  option: StartOption | null;
  onConnected: () => void;
  onUse: (o: StartOption) => void;
}

export function OwnChatGpt({ option, onConnected, onUse }: OwnChatGptProps) {
  const [signedIn, setSignedIn] = useState(false);
  const use = useRef(onUse);
  use.current = onUse;
  useEffect(() => {
    if (!signedIn || !option) return;
    setSignedIn(false);
    use.current(option);
  }, [signedIn, option]);

  if (option) return <Way icon={UserRound} title={t("chatgptSignIn.title")} note={t("firstRun.cost.plan")} onClick={() => onUse(option)} />;
  return (
    <div className="start-account">
      <ChatGptSignIn
        compact
        onConnected={() => {
          setSignedIn(true);
          onConnected();
        }}
      />
    </div>
  );
}
