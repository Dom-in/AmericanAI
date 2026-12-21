import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Segmented } from "@/components/ui";
import { extensionsApi, type NewServerInput } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { splitArgs } from "@/lib/extensions";
import { toast } from "@/lib/toast";
import { useT } from "@/lib/i18n";

export function AddServerDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [kind, setKind] = useState<"local" | "remote">("local");
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [url, setUrl] = useState("");
  const add = useMutation({
    mutationFn: (input: NewServerInput) => extensionsApi.mcpAdd(input),
    onSuccess: (v) => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      toast("success", t("extensions.addedToast", { name: v.server.name }), t("extensions.addedToastBody"));
      setName("");
      setCommand("");
      setUrl("");
      onClose();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (kind === "local") {
      const [cmd, ...args] = splitArgs(command);
      add.mutate({ kind: "local", name: name.trim(), command: cmd ?? "", args });
    } else {
      add.mutate({ kind: "remote", name: name.trim(), url: url.trim() });
    }
  };
  const ready = name.trim() !== "" && (kind === "local" ? command.trim() !== "" : url.trim() !== "");
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={t("extensions.addTitle")}
      description={t("extensions.addDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="add-mcp" busy={add.isPending} why={!ready && t("whyOff.missing")}>
            {t("extensions.addUntrusted")}
          </Button>
        </>
      }
    >
      <form id="add-mcp" className="form" onSubmit={submit}>
        <Segmented
          label={t("extensions.kind")}
          value={kind}
          onChange={setKind}
          options={[
            { value: "local", label: t("extensions.kindLocal") },
            { value: "remote", label: t("extensions.kindRemote") },
          ]}
        />
        <Field label={t("extensions.name")}>{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
        {kind === "local" ? (
          <Field label={t("extensions.command")} hint={t("extensions.commandHint")}>
            {(p) => <input className="input mono" value={command} onChange={(e) => setCommand(e.target.value)} {...p} />}
          </Field>
        ) : (
          <Field label={t("extensions.address")} hint={t("extensions.addressHint")}>
            {(p) => <input className="input mono" value={url} onChange={(e) => setUrl(e.target.value)} {...p} />}
          </Field>
        )}
        <p className="muted">{t("extensions.noAuth")}</p>
        {add.error && <ErrorState compact error={add.error} title={t("extensions.addFailed")} />}
      </form>
    </Dialog>
  );
}
