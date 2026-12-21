/**
 * Add / Added / In review. Adding a built-in switches it on for everyone;
 * an official skill or a source's package is fetched into the normal review,
 * where the owner approves it. Approval never happens here. After an official
 * skill is approved, the owner is asked who should have it.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, Download, Plus, RefreshCw } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button } from "@/components/ui";
import { extensionsApi, type SkillReview } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { SkillReviewDialog } from "@/features/extensions/SkillReviewDialog";
import { AddToDialog, type GiveSkill } from "./AddToDialog";
import { skillMarketApi, type EssentialsPack, type MarketItem } from "./api";
import { isOfficialDownload } from "./logic";

export function useRefreshSkills() {
  const client = useQueryClient();
  return () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
}

/** Start of the package id of every official download (aai-skills official.rs). */
const OFFICIAL_DOWNLOAD_PREFIX = "americanai.market.";

/** The review dialog for a fetched version, opened from a card or the detail page. */
export function useReviewDialog(): { open: (packageId: string, version: string) => void; show: (r: SkillReview) => void; addTo: (item: MarketItem) => void; dialog: ReactNode } {
  const t = useT();
  const refresh = useRefreshSkills();
  const [review, setReview] = useState<SkillReview | null>(null);
  const [give, setGive] = useState<GiveSkill | null>(null);
  const load = useMutation({
    mutationFn: ({ packageId, version }: { packageId: string; version: string }) => extensionsApi.skillReview(packageId, version),
    onSuccess: setReview,
    onError: (err) => toast("error", t("marketplaceSkills.reviewNotOpened"), err.message),
  });
  return {
    open: (packageId, version) => load.mutate({ packageId, version }),
    show: setReview,
    addTo: (item) => item.skill && setGive({ packageId: item.package_id, skill: item.skill, name: item.name }),
    dialog: (
      <>
        <SkillReviewDialog
          review={review}
          onClose={() => {
            setReview(null);
            refresh();
          }}
          onApproved={(r) => {
            // A first download: nobody has it yet, so ask who should.
            const skill = r.skills[0]?.skill.name;
            if (skill && !r.version.diff && r.package.id.startsWith(OFFICIAL_DOWNLOAD_PREFIX)) setGive({ packageId: r.package.id, skill, name: r.version.manifest.name });
          }}
        />
        {give && <AddToDialog give={give} onClose={() => setGive(null)} />}
      </>
    ),
  };
}

export interface AddButtonProps {
  item: MarketItem;
  onReview: (packageId: string, version: string) => void;
  onShowReview?: (r: SkillReview) => void;
  /** Opens the "Add to" choice for a downloaded official skill. */
  onAddTo?: (item: MarketItem) => void;
  /** For cards: a page of them should not shout. */
  quiet?: boolean;
}

export function AddButton({ item, onReview, onShowReview, onAddTo, quiet }: AddButtonProps) {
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
  const download = isOfficialDownload(item);
  if (item.state.state === "added" && item.update) {
    return (
      <Button size="sm" variant={quiet ? "secondary" : "primary"} icon={RefreshCw} busy={add.isPending} onClick={() => add.mutate()} aria-label={t("officialSkills.updateLabel", { name: item.name, version: item.update.version })}>
        {t("officialSkills.update")}
      </Button>
    );
  }
  if (item.state.state === "added" && download && onAddTo) {
    return (
      <Button size="sm" variant={quiet ? "secondary" : "primary"} icon={Plus} onClick={() => onAddTo(item)} aria-label={t("officialSkills.addToLabel", { name: item.name })}>
        {t("officialSkills.addTo")}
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
    <Button
      size="sm"
      variant={quiet ? "secondary" : "primary"}
      icon={download ? Download : Plus}
      busy={add.isPending}
      onClick={() => add.mutate()}
      aria-label={t(download ? "officialSkills.downloadLabel" : "marketplaceSkills.addLabel", { name: item.name })}
    >
      {t(download ? "officialSkills.download" : "marketplaceSkills.add")}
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
