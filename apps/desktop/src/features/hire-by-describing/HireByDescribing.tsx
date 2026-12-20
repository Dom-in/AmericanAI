/**
 * The whole path, ready to mount: describe the job, change and save the draft,
 * then the ordinary hire dialog on the saved job (name, AI, confirm).
 */
import { useQueryClient } from "@tanstack/react-query";
import { useMemo, useRef, useState } from "react";
import { HireDialog } from "@/features/hire-from-profile/HireDialog";
import type { JobProfile } from "@/features/hire-from-profile/types";
import type { OrgView } from "@/lib/api";
import { draftJob, hireApi } from "@/lib/api-jobs";
import { companyWizardApi } from "@/lib/api-staffing";
import { queryKeys } from "@/lib/events";
import { toast } from "@/lib/toast";
import { DescribeJobDialog, type DescribeApi } from "./DescribeJobDialog";
import { hireOrg, keptNotice } from "./logic";

// One object, so the dialog does not reload.
const describeApi: DescribeApi = { draftJob, listConnectedPool: companyWizardApi.listConnectedPool, hire: hireApi };

export interface HireByDescribingProps {
  companyId: string;
  org: OrgView;
  onClose: () => void;
  initialDescription?: string;
}

export function HireByDescribing({ companyId, org, onClose, initialDescription }: HireByDescribingProps) {
  const client = useQueryClient();
  const [saved, setSaved] = useState<JobProfile | null>(null);
  const [pickReady, setPickReady] = useState(false);
  const hired = useRef(false);
  const forHire = useMemo(() => hireOrg(companyId, org), [companyId, org]);
  if (!saved && !pickReady) {
    return <DescribeJobDialog api={describeApi} companyId={companyId} companyName={forHire.company_name} onClose={onClose} onSaved={setSaved} onPickReady={() => setPickReady(true)} {...(initialDescription === undefined ? {} : { initialDescription })} />;
  }
  return (
    <HireDialog
      open
      api={hireApi}
      org={forHire}
      {...(saved ? { initial: { profileId: saved.id, step: "details" as const } } : {})}
      onClose={() => {
        // The job is in the library since "Save": say so, or closing looks like losing it.
        if (saved && !hired.current) toast("info", ...keptNotice(saved.spec.title));
        onClose();
      }}
      onHired={(outcome) => {
        hired.current ||= outcome.status === "hired";
        void client.invalidateQueries({ queryKey: queryKeys.org });
        void client.invalidateQueries({ queryKey: queryKeys.companies });
      }}
    />
  );
}
