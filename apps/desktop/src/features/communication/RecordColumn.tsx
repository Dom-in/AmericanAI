/** The list: channels and conversations by kind, and what a search found in them. */
import { Hash, ListFilter, ListTodo, Megaphone, Plus, Search, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Link } from "react-router";
import { LoadProblem } from "@/components/LoadProblem";
import { AvatarStack } from "@/components/avatar";
import { Button, IconButton, Skeleton, cx } from "@/components/ui";
import { PersonAvatar } from "@/features/chat/PersonAvatar";
import { Popover } from "@/features/chat/Popover";
import { rowTime } from "@/features/chat/people";
import type { RecordConversation, RecordKind, RecordList, RecordQuery } from "@/lib/api-communication";
import { formatDateTime, formatInt } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { searchable } from "@/lib/search";
import { useRecordSearch } from "./data";
import { NO_QUERY, employeesIn, groups, nameOf, narrowed, previewOf, snippet, titleOf, type Me, type People } from "./logic";

const KINDS: readonly RecordKind[] = ["channel", "announcements", "direct", "task"];
const DELAY_MS = 250;

interface Props {
  record: RecordList | undefined;
  loading: boolean;
  error: Error | null;
  onRetry: () => void;
  people: People;
  me: Me;
  query: RecordQuery;
  onQuery: (next: Partial<RecordQuery>) => void;
  activeId: string | undefined;
  /** Null when everything is shown. */
  onMore: (() => void) | null;
  onNewChannel: (() => void) | null;
  onAnnounce: (() => void) | null;
}

export function RecordColumn({ record, loading, error, onRetry, people, me, query, onQuery, activeId, onMore, onNewChannel, onAnnounce }: Props) {
  const t = useT();
  const [text, setText] = useState("");
  const [asked, setAsked] = useState("");
  useEffect(() => {
    const words = text.trim();
    const timer = setTimeout(() => setAsked(searchable(words) ? words : ""), DELAY_MS);
    return () => clearTimeout(timer);
  }, [text]);
  const several = (record?.companies.length ?? 0) > 1;
  const companyName = (c: RecordConversation) => (several && !query.company ? (record?.companies.find((x) => x.id === c.company_id)?.name ?? null) : null);

  return (
    <nav className="people" aria-label={t("communication.list")} data-route-focus="keep">
      <div className="people-top">
        <div className="people-search">
          <Search size={15} aria-hidden />
          <input
            type="search"
            value={text}
            placeholder={t("communication.search")}
            aria-label={t("communication.search")}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Escape" || !text) return;
              e.preventDefault();
              setText("");
            }}
          />
          {text && <IconButton icon={X} size={13} label={t("chat.clearSearch")} onClick={() => setText("")} />}
          <Popover label={t("chat.filter")} icon={ListFilter} active={narrowed(query)}>
            <FilterMenu record={record} query={query} onQuery={onQuery} />
          </Popover>
        </div>
        {onNewChannel && onAnnounce && (
          <Popover label={t("communication.write")} icon={Plus}>
            {(close) => (
              <div className="chat-menu">
                <button
                  type="button"
                  onClick={() => {
                    close();
                    onNewChannel();
                  }}
                >
                  <Hash size={15} aria-hidden />
                  <span>{t("communication.newChannel")}</span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    close();
                    onAnnounce();
                  }}
                >
                  <Megaphone size={15} aria-hidden />
                  <span>{t("communication.newAnnouncement")}</span>
                </button>
              </div>
            )}
          </Popover>
        )}
      </div>
      <div className="people-scroll">
        {loading && <Skeleton lines={5} />}
        {error && <LoadProblem compact error={error} title={t("communication.listFailed")} onRetry={onRetry} />}
        {record && asked && <Found text={asked} query={query} people={people} me={me} companyName={companyName} />}
        {record && !asked && (
          <>
            {groups(record).map((g) => (
              <section key={g.key} className="people-group" aria-labelledby={`record-${g.key}`}>
                <h2 id={`record-${g.key}`} className="record-heading">
                  {t(`communication.group.${g.key}`)}
                </h2>
                <ul>
                  {g.conversations.map((c) => (
                    <Row key={c.channel_id} conversation={c} people={people} me={me} active={c.channel_id === activeId} companyName={companyName(c)} />
                  ))}
                </ul>
              </section>
            ))}
            {onMore && (
              <Button size="sm" variant="ghost" onClick={onMore}>
                {t("communication.showMore")}
              </Button>
            )}
            {record.has_more && !onMore && <p className="people-group-hint">{t("communication.narrowDown")}</p>}
            {record.conversations.length === 0 && narrowed(query) && (
              <div className="people-none">
                <p>{t("communication.noneMatch")}</p>
                <Button size="sm" onClick={() => onQuery(NO_QUERY)}>
                  {t("communication.showAll")}
                </Button>
              </div>
            )}
          </>
        )}
      </div>
    </nav>
  );
}

function FilterMenu({ record, query, onQuery }: { record: RecordList | undefined; query: RecordQuery; onQuery: (next: Partial<RecordQuery>) => void }) {
  const t = useT();
  const companies = record?.companies ?? [];
  const shown = companies.filter((c) => !query.company || c.id === query.company);
  return (
    <div className="chat-menu">
      {companies.length > 1 && (
        <label className="record-filter-field">
          <span>{t("chat.filterCompany")}</span>
          {/* Someone of another company cannot be in this one's conversations. */}
          <select className="select" value={query.company ?? ""} onChange={(e) => onQuery({ company: e.target.value || null, employee: null })}>
            <option value="">{t("chat.everyCompany")}</option>
            {companies.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
      )}
      <label className="record-filter-field">
        <span>{t("communication.filterPerson")}</span>
        <select className="select" value={query.employee ?? ""} onChange={(e) => onQuery({ employee: e.target.value || null })}>
          <option value="">{t("chat.state.any")}</option>
          {shown.map((c) => (
            <optgroup key={c.id} label={c.name}>
              {c.people.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.retired ? t("communication.personLeft", { name: p.name }) : p.name}
                </option>
              ))}
            </optgroup>
          ))}
        </select>
      </label>
      <label className="record-filter-field">
        <span>{t("communication.filterKind")}</span>
        <select className="select" value={query.kind ?? ""} onChange={(e) => onQuery({ kind: (e.target.value || null) as RecordKind | null })}>
          <option value="">{t("communication.kind.all")}</option>
          {KINDS.map((k) => (
            <option key={k} value={k}>
              {t(`communication.kind.${k}`)}
            </option>
          ))}
        </select>
      </label>
      <label>
        <input type="checkbox" checked={query.archived ?? false} onChange={(e) => onQuery({ archived: e.target.checked })} />
        {t("communication.withArchived")}
      </label>
    </div>
  );
}

/** What a conversation is, as a picture: who it is with, or a sign for its kind. */
export function RecordMark({ conversation: c, people, unread = 0 }: { conversation: RecordConversation; people: People; unread?: number }) {
  const t = useT();
  const ids = employeesIn(c);
  const only = ids.length === 1 ? ids[0] : undefined;
  if (c.kind === "direct" && only) return <PersonAvatar id={only} name={people.get(only)?.name ?? ""} size="lg" unread={unread} />;
  if (c.kind === "direct")
    return (
      <span className="record-pair">
        <AvatarStack people={ids.map((id) => ({ id, name: people.get(id)?.name ?? "" }))} max={2} decorative />
      </span>
    );
  const Icon = c.kind === "announcements" ? Megaphone : c.kind === "task" ? ListTodo : Hash;
  return (
    <span className="chat-avatar record-mark">
      <Icon size={18} aria-hidden />
      {unread > 0 && (
        <span className="chat-avatar-count num">
          <span aria-hidden>{unread > 99 ? "99+" : formatInt(unread)}</span>
          <span className="sr-only">{t("chat.unreadCount", { count: unread })}</span>
        </span>
      )}
    </span>
  );
}

function Row({ conversation: c, people, me, active, companyName }: { conversation: RecordConversation; people: People; me: Me; active: boolean; companyName: string | null }) {
  const t = useT();
  const last = c.last_message;
  const title = titleOf(c, people);
  const tag = c.archived ? t("communication.archivedTag") : companyName;
  return (
    <li>
      <Link to={`/communication/${c.channel_id}`} className={cx("person", active && "is-active", c.unread > 0 && "is-unread")} aria-current={active ? "page" : undefined}>
        <RecordMark conversation={c} people={people} unread={c.unread} />
        <span className="person-text">
          <span className="person-top">
            <span className="person-name truncate" title={title}>
              {title}
            </span>
            {tag && <span className="person-role truncate">{tag}</span>}
            {last && (
              <time className="person-time num" dateTime={last.created_at} title={formatDateTime(last.created_at)}>
                {rowTime(last.created_at)}
              </time>
            )}
          </span>
          <span className="person-preview truncate">{previewOf(last, people, me)}</span>
        </span>
      </Link>
    </li>
  );
}

function Found({ text, query, people, me, companyName }: { text: string; query: RecordQuery; people: People; me: Me; companyName: (c: RecordConversation) => string | null }) {
  const t = useT();
  const found = useRecordSearch(text, query);
  if (found.isPending) return <Skeleton lines={5} />;
  if (!found.data) return <LoadProblem compact error={found.error} title={t("communication.searchFailed")} onRetry={() => void found.refetch()} />;
  const places = new Map(found.data.pages.flatMap((p) => p.conversations.map((c) => [c.channel_id, c] as const)));
  const messages = found.data.pages.flatMap((p) => p.messages);
  if (messages.length === 0)
    return (
      <div className="people-none" role="status">
        <p>{t("communication.nothingFound")}</p>
        {narrowed(query) && <p>{t("communication.nothingFoundFiltered")}</p>}
      </div>
    );
  return (
    <section className="people-group" aria-labelledby="record-found">
      <h2 id="record-found" className="record-heading">
        {t("communication.found")}
      </h2>
      <ul>
        {messages.map((m) => {
          const place = places.get(m.channel_id);
          if (!place) return null;
          const where = [titleOf(place, people), companyName(place)].filter(Boolean).join(" · ");
          return (
            <li key={m.id}>
              <Link to={`/communication/${m.channel_id}?at=${m.id}`} className="person record-hit">
                <span className="person-text">
                  <span className="person-top">
                    <span className="person-name truncate">{nameOf(m.author, people, me)}</span>
                    <time className="person-time num" dateTime={m.created_at} title={formatDateTime(m.created_at)}>
                      {rowTime(m.created_at)}
                    </time>
                  </span>
                  <span className="record-hit-text">{snippet(m.body, text)}</span>
                  <span className="person-preview truncate">{where}</span>
                </span>
              </Link>
            </li>
          );
        })}
      </ul>
      {found.hasNextPage && (
        <Button size="sm" variant="ghost" busy={found.isFetchingNextPage} onClick={() => void found.fetchNextPage()}>
          {t("communication.showMore")}
        </Button>
      )}
    </section>
  );
}
