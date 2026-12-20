import { MessageCircleQuestion } from "lucide-react";
import { EmptyState, Page, Panel, Skeleton } from "@/components/ui";
import { t } from "@/lib/i18n";
import { QuestionCards } from "./QuestionCards";

/** Every question waiting for the owner, longest wait first. Opened from "Needs you". */
export function QuestionsPage() {
  return (
    <Page title={t("questions.title")} description={t("questions.description")}>
      <QuestionCards
        loading={<Skeleton lines={4} />}
        empty={
          <Panel>
            <EmptyState icon={MessageCircleQuestion} title={t("questions.empty")}>
              <p>{t("questions.emptyBody")}</p>
            </EmptyState>
          </Panel>
        }
      />
    </Page>
  );
}
