/** The workspace: conversations on the left, the open thread (or today's overview) on the right. */
import { MessageSquarePlus, Sparkles } from "lucide-react";
import { useEffect } from "react";
import { useNavigate, useParams } from "react-router";
import { useAppActions } from "@/app/actions";
import { Button, EmptyState, Skeleton } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { useConversations } from "@/lib/queries";
import { TodayPanel } from "@/features/home/TodayPanel";
import { ConversationList } from "./ConversationList";
import { ThreadView } from "./ThreadView";

export function WorkspacePage() {
  const t = useT();
  const { conversationId } = useParams();
  const navigate = useNavigate();
  const conversations = useConversations();
  const actions = useAppActions();

  // Opening the workspace without a conversation selects the most recent one.
  const first = conversations.data?.[0]?.id;
  useEffect(() => {
    if (!conversationId && first) navigate(`/workspace/${first}`, { replace: true });
  }, [conversationId, first, navigate]);

  return (
    <div className="with-today">
      <div className="workspace">
        <ConversationList conversations={conversations.data} loading={conversations.isPending} error={conversations.error} activeId={conversationId} onNew={() => void actions.newConversation()} />
        <section className="thread-pane" aria-label={t("workspace.conversation")}>
          {conversationId ? (
            <ThreadView key={conversationId} conversationId={conversationId} />
          ) : conversations.isPending ? (
            <Skeleton />
          ) : (
            <div className="thread-empty">
              <EmptyState
                icon={Sparkles}
                title={t("workspace.startTitle")}
                actions={
                  <Button variant="primary" icon={MessageSquarePlus} onClick={() => void actions.newConversation()}>
                    {t("workspace.newConversation")}
                  </Button>
                }
              >
                <p>{t("workspace.startBody")}</p>
              </EmptyState>
            </div>
          )}
        </section>
      </div>
      <TodayPanel />
    </div>
  );
}
