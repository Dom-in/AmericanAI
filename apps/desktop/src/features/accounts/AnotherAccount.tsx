/** One more account of a service that is connected already. */
import { UserPlus } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import { ChatGptSignIn } from "@/features/chatgpt-sign-in";
import { t } from "@/lib/i18n";
import { Way } from "./Way";

export function AnotherChatGpt() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Way icon={UserPlus} title={t("connectAi.chatgptAgainTitle")} action={<Button onClick={() => setOpen(true)}>{t("connectAi.anotherAction")}</Button>}>
        {t("connectAi.chatgptAgainBody")}
      </Way>
      {open && (
        <Dialog open size="sm" title={t("connectAi.chatgptAgainTitle")} description={t("connectAi.chatgptAgainBody")} onClose={() => setOpen(false)}>
          <ChatGptSignIn another onConnected={() => setOpen(false)} />
        </Dialog>
      )}
    </>
  );
}
