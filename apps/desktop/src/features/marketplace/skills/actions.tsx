/**
 * Add / Added / In review. Adding a built-in switches it on for everyone;
 * adding a source's package fetches it into the normal review, where the
 * owner approves it. Approval never happens here.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, Plus } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button } from "@/components/ui";
import { extensionsApi, type SkillReview } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { SkillReviewDialog } from "@/features/extensions/SkillReviewDialog";
import { skillMarketApi, type EssentialsPack, type MarketItem } from "./api";

export function useRefreshSkills() {
  const client = useQueryClient();
  return () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
}

/** The review dialog for a fetched version, opened from a card or the detail page. */
export function useReviewDialog(): { open: (packageId: string, version: string) => void; show: (r: SkillReview) => void; dialog: ReactNode } {
  const t = useT();
  const refresh = useRefreshSkills();
  const [review, setReview] = useState<SkillReview | null>(null);
  const load = useMutation({
    mutationFn: ({ packageId, version }: { packageId: string; version: string }) => extensionsApi.skillReview(packageId, version),
    onSuccess: setReview,
    onError: (err) => toast("error", t("marketplaceSkills.reviewNotOpened"), err.message),
  });
  return {
    open: (packageId, version) => load.mutate({ packageId, version }),
    show: setReview,
    dialog: (
      <SkillReviewDialog
        review={review}
        onClose={() => {
          setReview(null);
          refresh();
        }}
      />
    ),
  };
}

/** `quiet` on cards: a page of them should not shout. */
export function AddButton({ item, onReview, onShowReview, quiet }: { item: MarketItem; quiet?: boolean; onReview: (packageId: string, version: string) => void; onShowReview?: (r: SkillReview) => void }) {
  const t = useT();
  const refresh = useRefreshSkills();
  const add = useMutation({
    mutationFn: () => skillMarketApi.add(item.key),
    onSuccess: (r) => {
      refresh();
      if (r.outcome === "enabled") toast("success", t("marketplaceSkills.added", { name: item.name }));
      else {
        toast("info", t("marketplaceSkills.fetchedForReview", { name: item.name }));
        if (onShowReview) onShowReview(r.review);
        else onReview(r.review.package.id, r.review.version.version);
      }
    },
    onError: (err) => toast("error", t("marketplaceSkills.notAdded", { name: item.name }), err.message),
  });
  if (item.state.state === "in_review") {
    const version = item.state.version;
    return (
      <Button size="sm" onClick={() => onReview(item.package_id, version)}>
        {t("marketplaceSkills.inReview")}
      </Button>
    );
  }
  if (item.state.state === "added") {
    return (
      <Button size="sm" icon={Check} disabled aria-label={t("marketplaceSkills.addedLabel", { name: item.name })}>
        {t("marketplaceSkills.addedShort")}
      </Button>
    );
  }
  return (
    <Button size="sm" variant={quiet ? "secondary" : "primary"} icon={Plus} busy={add.isPending} onClick={() => add.mutate()} aria-label={t("marketplaceSkills.addLabel", { name: item.name })}>
      {t("marketplaceSkills.add")}
    </Button>
  );
}

/** Switch on every built-in skill at once. Each is its own audited assignment. */
export function EssentialsButton({ essentials }: { essentials: EssentialsPack }) {
  const t = useT();
  const refresh = useRefreshSkills();
  const add = useMutation({
    mutationFn: skillMarketApi.addEssentials,
    onSuccess: (added) => {
      refresh();
      toast("success", t("marketplaceSkills.essentialsDone", { count: added.length }));
    },
    onError: (err) => toast("error", t("marketplaceSkills.essentialsFailed"), err.message),
  });
  const all = essentials.added >= essentials.skills.length;
  if (all) {
    return (
      <Button size="sm" icon={Check} disabled>
        {t("marketplaceSkills.addedShort")}
      </Button>
    );
  }
  return (
    <Button size="sm" variant="primary" icon={Plus} busy={add.isPending} onClick={() => add.mutate()}>
      {t("marketplaceSkills.addAll")}
    </Button>
  );
}
