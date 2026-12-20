import { useMutation } from "@tanstack/react-query";
import { KeyRound } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, Status } from "@/components/ui";
import { issuerHost, mcpSignInApi, type SignInStatus } from "@/lib/api-mcp-sign-in";
import type { McpServerId } from "@/lib/api-extensions";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { SignInDialog } from "./SignInDialog";
import "./mcp-sign-in.css";

interface Props {
  serverId: McpServerId;
  serverName: string;
  /** `McpServerView.sign_in`. */
  signIn: SignInStatus | null;
  /** `McpServerView.can_sign_in`: false for local programs and servers with a typed-in token. */
  canSignIn: boolean;
  /** Called after signing in or out, to reload the server. */
  onChanged: () => void;
}

/** Where a remote server's browser sign-in stands, with the one next step. Renders nothing where it does not apply. */
export function McpSignIn({ serverId, serverName, signIn, canSignIn, onChanged }: Props) {
  const t = useT();
  const [dialog, setDialog] = useState<"in" | "out" | null>(null);
  const signOut = useMutation({
    mutationFn: () => mcpSignInApi.signOut(serverId),
    onSuccess: (report) => {
      setDialog(null);
      onChanged();
      const told = report?.revocation === "failed" ? t("mcpSignIn.outFailed") : report?.revocation === "not_offered" ? t("mcpSignIn.outNotOffered") : undefined;
      toast(report?.revocation === "failed" ? "error" : "success", t("mcpSignIn.signedOut", { name: serverName }), told);
    },
    onError: (err) => {
      setDialog(null);
      toast("error", t("mcpSignIn.signOutFailed"), err.message);
    },
  });
  if (!canSignIn && !signIn) return null;
  const host = signIn ? issuerHost(signIn.issuer) : "";
  return (
    <div className="mcp-sign-in">
      {signIn?.state === "signed_in" && (
        <p>
          <Status tone="ok">{t("mcpSignIn.signedIn")}</Status> <span className="muted">{t("mcpSignIn.signedInAt", { host, when: formatRelative(signIn.signed_in_at) })}</span>
        </p>
      )}
      {signIn?.state === "ended" && (
        <p>
          <Status tone="warn">{t("mcpSignIn.ended")}</Status> <span className="muted">{t("mcpSignIn.endedBody", { host })}</span>
        </p>
      )}
      {signIn?.state === "needs_more_access" && (
        <p>
          <Status tone="warn">{t("mcpSignIn.moreAccess")}</Status> <span className="muted selectable">{t("mcpSignIn.moreAccessBody", { scopes: signIn.missing_scopes.join(", ") })}</span>
        </p>
      )}
      {!signIn && <p className="muted">{t("mcpSignIn.offer")}</p>}
      <div className="row-actions">
        {signIn?.state !== "signed_in" && (
          <Button size="sm" icon={KeyRound} onClick={() => setDialog("in")}>
            {t(signIn ? "mcpSignIn.again" : "mcpSignIn.start")}
          </Button>
        )}
        {signIn && (
          <Button size="sm" variant="ghost" onClick={() => setDialog("out")}>
            {t("mcpSignIn.signOut")}
          </Button>
        )}
      </div>
      {dialog === "in" && (
        <SignInDialog
          serverId={serverId}
          serverName={serverName}
          onClose={() => setDialog(null)}
          onDone={() => {
            setDialog(null);
            onChanged();
            toast("success", t("mcpSignIn.done", { name: serverName }), t("mcpSignIn.doneBody"));
          }}
        />
      )}
      <ConfirmDialog open={dialog === "out"} onClose={() => setDialog(null)} onConfirm={() => signOut.mutate()} title={t("mcpSignIn.signOutTitle", { name: serverName })} confirmLabel={t("mcpSignIn.signOut")} danger busy={signOut.isPending}>
        <p>{t("mcpSignIn.signOutBody", { host })}</p>
      </ConfirmDialog>
    </div>
  );
}
