/**
 * `/connect-ai/<employee>`: connect an AI for an employee the guided start made
 * without one. The same ways as the start's first step; then the employee
 * answers with it, and work that waited goes on.
 */
import { useNavigate, useParams } from "react-router";
import { ErrorState, Skeleton } from "@/components/ui";
import { t } from "@/lib/i18n";
import { useEmployeeProfile } from "@/lib/queries";
import { useFirstModel } from "@/features/chat/data";
import { FirstRunScreen } from "./FirstRunScreen";

export function ConnectAiPage() {
  const navigate = useNavigate();
  const { employeeId = "" } = useParams();
  const profile = useEmployeeProfile(employeeId);
  // Already in practice mode: practice is not offered again, only a real AI.
  const first = useFirstModel(employeeId);
  const practice = first !== null && first !== "automatic" && first.practice;
  if (profile.isPending) return <Skeleton lines={6} />;
  if (!profile.data) return <ErrorState error={profile.error} title={t("firstRun.problem.open")} onRetry={() => void profile.refetch()} />;
  return <FirstRunScreen connectFor={{ employeeId, name: profile.data.employee.name, practice }} onFinish={(path) => void navigate(path)} />;
}
