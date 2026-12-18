import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Segmented } from "@/components/ui";
import { extensionsApi, type NewServerInput } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { splitArgs } from "@/lib/extensions";
import { toast } from "@/lib/toast";

export function AddServerDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const client = useQueryClient();
  const [kind, setKind] = useState<"local" | "remote">("local");
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [url, setUrl] = useState("");
  const add = useMutation({
    mutationFn: (input: NewServerInput) => extensionsApi.mcpAdd(input),
    onSuccess: (v) => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      toast("success", `"${v.server.name}" added`, "It is untrusted and nothing runs until you approve it.");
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
      title="Add an MCP server"
      description="An MCP server is a third-party program or service. Treat it as untrusted: it can see what employees send it and its answers may try to mislead them."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="add-mcp" busy={add.isPending} disabled={!ready}>
            Add, untrusted
          </Button>
        </>
      }
    >
      <form id="add-mcp" className="form" onSubmit={submit}>
        <Segmented
          label="Kind"
          value={kind}
          onChange={setKind}
          options={[
            { value: "local", label: "Program on this computer" },
            { value: "remote", label: "Remote service" },
          ]}
        />
        <Field label="Name">{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
        {kind === "local" ? (
          <Field label="Command" hint="The program and its arguments, e.g. npx -y some-mcp-server. Nothing runs until you approve this exact command.">
            {(p) => <input className="input mono" value={command} onChange={(e) => setCommand(e.target.value)} {...p} />}
          </Field>
        ) : (
          <Field label="Address" hint="https://..., or http:// only for this computer.">
            {(p) => <input className="input mono" value={url} onChange={(e) => setUrl(e.target.value)} {...p} />}
          </Field>
        )}
        <p className="muted">Servers that need a password or token are not supported from this screen in this version.</p>
        {add.error && <ErrorState compact error={add.error} title="The server was not added" />}
      </form>
    </Dialog>
  );
}
