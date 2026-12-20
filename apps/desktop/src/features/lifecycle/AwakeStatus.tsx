import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { Status } from "@/components/ui";
import { LIFECYCLE_KEY, lifecycleApi, type AwakeState } from "@/lib/api-lifecycle";
import { t } from "@/lib/i18n";

/** Status bar: shown while the computer is being kept awake, or when Windows refused. Nothing otherwise. */
export function AwakeStatus() {
  const status = useQuery({ queryKey: LIFECYCLE_KEY, queryFn: lifecycleApi.status });
  return status.data ? <AwakeStatusView awake={status.data.awake} /> : null;
}

export function AwakeStatusView({ awake }: { awake: AwakeState }) {
  if (awake.state !== "active" && awake.state !== "failed") return null;
  return (
    <Link to="/settings" className="statusbar-link" title={t(`lifecycle.awake.${awake.state}`)}>
      <Status tone={awake.state === "active" ? "accent" : "warn"}>{t(awake.state === "active" ? "lifecycle.awakeBar" : "lifecycle.awakeBarFailed")}</Status>
    </Link>
  );
}
