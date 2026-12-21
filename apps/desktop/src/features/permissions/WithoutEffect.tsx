import { useQuery } from "@tanstack/react-query";
import { LoadProblem } from "@/components/LoadProblem";
import { toolLabel } from "@/features/hire-from-profile/logic";
import { unaskedApi, type Held } from "@/lib/api-unasked";
import { GRANTS_KEY } from "@/lib/grants";
import { formatList, t } from "@/lib/i18n";

/** What someone was given that has no effect yet. Giving them anything puts all of it into effect, so each is named. */
export function WithoutEffect({ name, held }: { name: string; held: readonly Held[] }) {
  if (held.length === 0) return null;
  const names = held.map((h) => (toolLabel(h.tool) === h.tool ? h.label : toolLabel(h.tool)));
  return <p className="note note-warn">{t("unasked.withoutEffect", { name, list: formatList(names) })}</p>;
}

/**
 * The same for a screen that does not show the whole list. Nothing may be given before `named` is there:
 * the person has to see it first.
 */
export function useWithoutEffect(employeeId: string | undefined, name: string) {
  const view = useQuery({ queryKey: [...GRANTS_KEY, "unasked", employeeId], queryFn: () => unaskedApi.view(employeeId!), enabled: employeeId !== undefined });
  const held = view.data?.without_effect;
  return {
    named: employeeId === undefined ? [] : held?.map((h) => h.tool),
    note: view.error ? <LoadProblem compact error={view.error} title={t("unasked.loadFailed")} onRetry={() => void view.refetch()} /> : held && <WithoutEffect name={name} held={held} />,
  };
}
