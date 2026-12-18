import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { api, type Employee } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";

export function EditEmployeeDialog({ employee, onClose }: { employee: Employee; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState(employee.name);
  const [title, setTitle] = useState(employee.title);
  const [description, setDescription] = useState(employee.description);
  const save = useMutation({
    mutationFn: () => api.employeeUpdate(employee.id, { name: name.trim(), title: title.trim(), description: description.trim() }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      toast("success", tt("org.employeeUpdated"));
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={tt("org.editEmployee", { name: employee.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="edit-employee" busy={save.isPending}>
            {tt("common.save")}
          </Button>
        </>
      }
    >
      <form
        id="edit-employee"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <div className="form-row">
          <Field label={tt("org.name")}>{(p) => <input className="input" value={name} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
          <Field label={tt("org.jobTitle")}>{(p) => <input className="input" value={title} onChange={(e) => setTitle(e.target.value)} {...p} />}</Field>
        </div>
        <Field label={tt("org.responsibleFor")} optional>
          {(p) => <textarea className="textarea" rows={3} value={description} onChange={(e) => setDescription(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title={tt("org.changeRefused")} />}
      </form>
    </Dialog>
  );
}
