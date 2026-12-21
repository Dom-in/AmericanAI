import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui";
import { extAgentsApi } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** The owner lets one employee change files in their tasks. Tasks that were held for it go on by themselves. */
export function AllowFiles({ employeeId, name }: { employeeId: string; name: string }) {
  const t = useT();
  const client = useQueryClient();
  const allow = useMutation({
    mutationFn: () => extAgentsApi.allowFiles(employeeId),
    onError: (e: Error) => toast("error", t("externalAgents.allowFilesFailed"), e.message),
    onSettled: () => {
      for (const queryKey of [queryKeys.org, queryKeys.extAgents, queryKeys.work, queryKeys.tasks]) void client.invalidateQueries({ queryKey });
    },
  });
  return (
    <Button size="sm" variant="primary" onClick={() => allow.mutate()} busy={allow.isPending}>
      {t("externalAgents.allowFiles", { name })}
    </Button>
  );
}
