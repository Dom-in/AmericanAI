/** Ways to connect one more account of a service that is connected already. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { UserPlus } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field } from "@/components/ui";
import { ChatGptSignIn } from "@/features/chatgpt-sign-in";
import { vendorSignInApi } from "@/lib/api-vendor-sign-in";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { CLAUDE } from "./SignInCards";
import { Way } from "./Way";

/** As many characters as the backend takes (aai_extagent::accounts). */
const NAME_LENGTH = 40;

function AddClaudeDialog({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const add = useMutation({
    mutationFn: async () => {
      const added = await vendorSignInApi.addAccount(CLAUDE, name.trim());
      try {
        await vendorSignInApi.start(added.agent_id, added.opens_browser ? "browser" : "window");
      } catch (e) {
        // The account is there, with its own sign-in button.
        toast("error", t("vendorSignIn.startFailed", { app: added.app }), e instanceof Error ? e.message : String(e));
      }
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: queryKeys.extAgents });
      onClose();
    },
  });
  return (
    <Dialog
      open
      size="sm"
      title={t("connectAi.claudeAgainTitle")}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="add-claude-account" busy={add.isPending} disabled={name.trim() === ""}>
            {t("connectAi.addAndSignIn")}
          </Button>
        </>
      }
    >
      <form
        id="add-claude-account"
        className="add-account-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (name.trim() !== "" && !add.isPending) add.mutate();
        }}
      >
        <Field label={t("connectAi.accountName")} hint={t("connectAi.accountNameHint")} error={add.error?.message}>
          {(props) => <input {...props} className="input" value={name} maxLength={NAME_LENGTH} autoComplete="off" data-autofocus onChange={(e) => setName(e.target.value)} />}
        </Field>
        <p>{t("vendorSignIn.checkAccount", { vendor: "Anthropic" })}</p>
        <p className="muted">{t("connectAi.accountsApart")}</p>
      </form>
    </Dialog>
  );
}

export function AnotherClaude() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Way icon={UserPlus} title={t("connectAi.claudeAgainTitle")} action={<Button onClick={() => setOpen(true)}>{t("connectAi.anotherAction")}</Button>}>
        {t("connectAi.claudeAgainBody")}
      </Way>
      {open && <AddClaudeDialog onClose={() => setOpen(false)} />}
    </>
  );
}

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
