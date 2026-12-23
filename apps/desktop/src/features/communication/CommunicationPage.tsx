/**
 * Channels, announcements and the record of what everyone wrote. Talking with one employee stays
 * in Chat; those conversations show here only to be found, with a link to go on there.
 * `/communication/<channel id>` opens one; `?at=<message id>` opens it at a message.
 */
import { Building2, Hash, MessagesSquare, UserPlus } from "lucide-react";
import { useMemo, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { Button, EmptyState, Skeleton, cx } from "@/components/ui";
import { SplitView } from "@/components/SplitView";
import type { RecordConversation, RecordQuery } from "@/lib/api-communication";
import { useT } from "@/lib/i18n";
import { useSessionState } from "@/lib/queries";
import { AnnounceDialog, ChannelDialog } from "./ChannelDialogs";
import { ConversationView } from "./ConversationView";
import { useCommunicationEvents, useRecord } from "./data";
import { NO_QUERY, peopleById } from "./logic";
import { RecordColumn } from "./RecordColumn";
import "@/features/chat/chat.css";
import "./communication.css";

/** Conversations loaded at once; "Show more" adds as many, up to `MOST`. */
const STEP = 100;
const MOST = 500;

type Open = { dialog: "channel"; channel: RecordConversation | null } | { dialog: "announce" } | null;

export function CommunicationPage() {
  const t = useT();
  const navigate = useNavigate();
  const { channelId } = useParams();
  const [params] = useSearchParams();
  const at = params.get("at");
  const [query, setQuery] = useState<RecordQuery>(NO_QUERY);
  const [limit, setLimit] = useState(STEP);
  const [open, setOpen] = useState<Open>(null);
  useCommunicationEvents();
  const record = useRecord({ ...query, limit });
  const user = useSessionState().data?.user;
  const me = useMemo(() => (user ? { id: user.id, role: user.role } : null), [user]);
  const companies = useMemo(() => record.data?.companies ?? [], [record.data]);
  const people = useMemo(() => peopleById(companies), [companies]);
  const staffed = companies.filter((c) => c.people.some((p) => !p.retired));
  const close = () => setOpen(null);
  const show = (id: string) => {
    close();
    void navigate(`/communication/${id}`);
  };

  const newChannel = (
    <Button variant="primary" icon={Hash} onClick={() => setOpen({ dialog: "channel", channel: null })}>
      {t("communication.newChannel")}
    </Button>
  );
  const detail = channelId ? (
    <ConversationView key={`${channelId}:${at ?? ""}`} channelId={channelId} at={at} companies={companies} people={people} me={me} onEdit={(channel) => setOpen({ dialog: "channel", channel })} />
  ) : record.isPending ? (
    <div className="conversation-none">
      <Skeleton lines={4} />
    </div>
  ) : !record.data ? null : (
    <div className="conversation-none">
      {companies.length === 0 ? (
        <EmptyState
          icon={Building2}
          title={t("communication.noCompanyTitle")}
          actions={
            <Link to="/welcome" className="btn btn-primary">
              {t("chat.startAction")}
            </Link>
          }
        >
          <p>{t("communication.noCompanyBody")}</p>
        </EmptyState>
      ) : staffed.length === 0 ? (
        <EmptyState
          icon={UserPlus}
          title={t("communication.nobodyTitle")}
          actions={
            <Link to="/employees" className="btn btn-primary">
              {t("communication.nobodyAction")}
            </Link>
          }
        >
          <p>{t("communication.nobodyBody")}</p>
        </EmptyState>
      ) : record.data.conversations.length === 0 ? (
        <EmptyState icon={MessagesSquare} title={t("communication.emptyTitle")} actions={newChannel}>
          <p>{t("communication.emptyBody")}</p>
        </EmptyState>
      ) : (
        <EmptyState icon={MessagesSquare} title={t("communication.pickTitle")} actions={newChannel}>
          <p>{t("communication.pickBody")}</p>
        </EmptyState>
      )}
    </div>
  );

  return (
    <>
      {/* Names the window and the page when no channel is open; an open channel's heading names it then. */}
      {!channelId && <h1 className="sr-only">{t("nav.area.communication.label")}</h1>}
      <SplitView
        className={cx("chat", channelId ? "has-chat" : "has-list")}
        list={
          <RecordColumn
            record={record.data}
            loading={record.isPending}
            error={record.error}
            onRetry={() => void record.refetch()}
            people={people}
            me={me}
            query={query}
            onQuery={(next) => {
              setQuery((q) => ({ ...q, ...next }));
              setLimit(STEP);
            }}
            activeId={channelId}
            onMore={record.data?.has_more && limit < MOST ? () => setLimit((n) => n + STEP) : null}
            onNewChannel={staffed.length > 0 ? () => setOpen({ dialog: "channel", channel: null }) : null}
            onAnnounce={staffed.length > 0 ? () => setOpen({ dialog: "announce" }) : null}
          />
        }
        detail={detail}
        storageKey="communication"
        defaultWidth={320}
        minWidth={232}
        maxWidth={440}
        listLabel={t("communication.list")}
        detailLabel={t("chat.conversation")}
      />
      {open?.dialog === "channel" && <ChannelDialog channel={open.channel} companies={open.channel ? companies : staffed} startCompany={query.company ?? null} onClose={close} onSaved={(c) => show(c.channel_id)} />}
      {open?.dialog === "announce" && <AnnounceDialog companies={staffed} startCompany={query.company ?? null} onClose={close} onSent={(m) => show(m.channel_id)} />}
    </>
  );
}
