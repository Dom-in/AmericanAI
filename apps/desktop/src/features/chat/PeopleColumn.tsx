/** The people column: search, filter, All / Unread, everyone grouped by team, and the archived conversations last. */
import { Archive, ArchiveRestore, ChevronDown, Ellipsis, ListFilter, MailOpen, PanelLeftClose, Pin, PinOff, Plus, Search, Users, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { Link } from "react-router";
import { AvatarStack } from "@/components/avatar";
import { Button, EmptyState, IconButton, Skeleton, cx } from "@/components/ui";
import { useChatPins, useMarkUnread, useSetArchived, useSetPinned } from "@/features/chat-tools";
import { LoadProblem } from "@/components/LoadProblem";
import type { ChatList } from "@/lib/api-chat";
import { debouncedAnnouncer } from "@/lib/announce";
import { formatDateTime, formatInt } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { NO_FILTER, archivedPeople, groupPeople, presenceText, previewText, rowTime, unreadChats, type PeopleFilter, type PeopleGroup, type PeopleState, type Person } from "./people";
import { PersonAvatar } from "./PersonAvatar";
import { Popover } from "./Popover";
import { closedGroups, useStored } from "./stored";
import { backendLine } from "@/lib/backendText";

interface Props {
  list: ChatList | undefined;
  loading: boolean;
  error: Error | null;
  onRetry: () => void;
  activeId: string | undefined;
  searchRef: RefObject<HTMLInputElement | null>;
  onAdd: () => void;
  onHide: () => void;
}

const STATES: readonly PeopleState[] = ["any", "working", "needs_you"];

export function PeopleColumn({ list, loading, error, onRetry, activeId, searchRef, onAdd, onHide }: Props) {
  const t = useT();
  const [filter, setFilter] = useState<PeopleFilter>(NO_FILTER);
  const [closed, setClosed] = useStored(closedGroups);
  const pins = useChatPins().data;
  const groups = useMemo(() => (list ? groupPeople(list, filter, pins) : []), [list, filter, pins]);
  const archived = useMemo(() => (list ? archivedPeople(list, filter) : []), [list, filter]);
  const [showArchived, setShowArchived] = useState(false);
  const shown = groups.reduce((n, g) => n + g.people.length, archived.length);
  const unread = unreadChats(list);
  const narrowed = filter.text.trim() !== "" || filter.state !== "any" || filter.companyId !== null;
  const everyone = list?.companies.reduce((n, c) => n + c.employees.length, 0) ?? 0;
  const patch = (next: Partial<PeopleFilter>) => setFilter((f) => ({ ...f, ...next }));

  const announcer = useRef(debouncedAnnouncer(500));
  useEffect(() => {
    if (filter.text.trim()) announcer.current.push(t("chat.foundPeople", { count: shown }));
    else announcer.current.cancel();
  }, [filter.text, shown, t]);

  // Arrow keys walk the team headings and people as one list; Enter opens.
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key) || e.ctrlKey || e.metaKey || e.altKey) return;
    const stops = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-stop]")];
    const at = stops.indexOf(document.activeElement as HTMLElement);
    if (at < 0) return;
    const to = e.key === "Home" ? 0 : e.key === "End" ? stops.length - 1 : at + (e.key === "ArrowDown" ? 1 : -1);
    e.preventDefault();
    if (to < 0) searchRef.current?.focus();
    else stops[to]?.focus();
  };
  const firstRow = useRef<HTMLDivElement>(null);
  const focusList = () => firstRow.current?.querySelector<HTMLElement>("a[data-stop]")?.focus();

  return (
    <nav className="people" aria-label={t("chat.people")} data-route-focus="keep">
      <div className="people-top">
        <div className="people-search">
          <Search size={15} aria-hidden />
          <input
            ref={searchRef}
            type="search"
            value={filter.text}
            placeholder={t("chat.search")}
            aria-label={t("chat.searchPeople")}
            onChange={(e) => patch({ text: e.target.value })}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                focusList();
              } else if (e.key === "Escape" && filter.text) {
                e.preventDefault();
                patch({ text: "" });
              }
            }}
          />
          {filter.text && <IconButton icon={X} size={13} label={t("chat.clearSearch")} onClick={() => patch({ text: "" })} />}
          <Popover label={t("chat.filter")} icon={ListFilter} active={filter.state !== "any" || filter.companyId !== null}>
            <FilterMenu filter={filter} list={list} onChange={patch} />
          </Popover>
        </div>
        <IconButton className="people-round" icon={Plus} size={17} label={t("chat.addPerson")} onClick={onAdd} />
      </div>

      <div className="people-tabs" role="group" aria-label={t("chat.show")}>
        <button type="button" aria-pressed={filter.tab === "all"} onClick={() => patch({ tab: "all" })}>
          {t("chat.all")}
        </button>
        <button type="button" aria-pressed={filter.tab === "unread"} onClick={() => patch({ tab: "unread" })}>
          {t("chat.unread")}
          {unread > 0 && <span className="people-tab-count num">{formatInt(unread)}</span>}
        </button>
        <IconButton className="people-hide" icon={PanelLeftClose} label={t("chat.hidePeople")} onClick={onHide} />
      </div>

      <div className="people-scroll" ref={firstRow} onKeyDown={onKeyDown}>
        {loading && <Skeleton lines={5} />}
        {error && <LoadProblem compact error={error} title={t("chat.listFailed")} onRetry={onRetry} />}
        {groups.map((g) => (
          <Group
            key={g.key}
            group={g}
            activeId={activeId}
            pins={pins}
            // A search shows its matches even in a group the owner keeps closed.
            closed={!narrowed && filter.tab === "all" && closed.includes(g.key)}
            onToggle={() => setClosed((c) => (c.includes(g.key) ? c.filter((k) => k !== g.key) : [...c, g.key]))}
          />
        ))}
        {archived.length > 0 && (
          <Group
            group={{ key: "archived", title: t("chatTools.archived"), companyName: null, people: archived, unread: archived.reduce((n, p) => n + p.unread, 0) }}
            hint={t("chatTools.archivedHint")}
            toggleLabel={t(showArchived || narrowed ? "chatTools.hideArchived" : "chatTools.showArchived")}
            activeId={activeId}
            pins={pins}
            // Closed until asked for; a search shows what it found in here too.
            closed={!showArchived && !narrowed}
            onToggle={() => setShowArchived((v) => !v)}
          />
        )}
        {list && shown === 0 && everyone > 0 && (
          <div className="people-none">
            <p>{t(narrowed ? "chat.nobodyFound" : "chat.allRead")}</p>
            <Button size="sm" onClick={() => setFilter(NO_FILTER)}>
              {t("chat.showEveryone")}
            </Button>
          </div>
        )}
        {list && everyone === 0 && (
          <EmptyState compact icon={Users} title={t("chat.nobodyYet")}>
            <p>{t("chat.nobodyYetBody")}</p>
          </EmptyState>
        )}
      </div>
    </nav>
  );
}

function FilterMenu({ filter, list, onChange }: { filter: PeopleFilter; list: ChatList | undefined; onChange: (next: Partial<PeopleFilter>) => void }) {
  const t = useT();
  const companies = list?.companies ?? [];
  return (
    <div className="chat-menu">
      <fieldset>
        <legend>{t("chat.filterState")}</legend>
        {STATES.map((s) => (
          <label key={s}>
            <input type="radio" name="chat-state" checked={filter.state === s} onChange={() => onChange({ state: s })} />
            {t(`chat.state.${s}`)}
          </label>
        ))}
      </fieldset>
      {companies.length > 1 && (
        <fieldset>
          <legend>{t("chat.filterCompany")}</legend>
          {[null, ...companies].map((c) => (
            <label key={c?.id ?? "all"}>
              <input type="radio" name="chat-company" checked={filter.companyId === (c?.id ?? null)} onChange={() => onChange({ companyId: c?.id ?? null })} />
              <span className="truncate">{c?.name ?? t("chat.everyCompany")}</span>
            </label>
          ))}
        </fieldset>
      )}
    </div>
  );
}

interface GroupProps {
  group: PeopleGroup;
  activeId: string | undefined;
  /** Undefined until they are known. */
  pins: readonly string[] | undefined;
  closed: boolean;
  onToggle: () => void;
  /** One line under the heading while the group is open. */
  hint?: string;
  /** What the heading button does, when its title alone does not say it. */
  toggleLabel?: string;
}

function Group({ group, activeId, pins, closed, onToggle, hint, toggleLabel }: GroupProps) {
  const t = useT();
  const id = `people-${group.key}`;
  return (
    <section className={cx("people-group", closed && "is-closed")}>
      <h2>
        <button type="button" data-stop aria-expanded={!closed} aria-controls={closed ? undefined : id} onClick={onToggle} title={toggleLabel}>
          {group.key === "archived" && <Archive size={14} aria-hidden className="people-group-icon" />}
          <span className="truncate">{group.title}</span>
          {group.companyName && <span className="people-group-company truncate">{group.companyName}</span>}
          {closed && (
            <span className="people-stack">
              <AvatarStack people={group.people.map((p) => ({ id: p.employee_id, name: p.name }))} decorative />
            </span>
          )}
          {closed && group.unread > 0 && (
            <span className="people-tab-count num">
              <span aria-hidden>{formatInt(group.unread)}</span>
              <span className="sr-only">{t("chat.unreadCount", { count: group.unread })}</span>
            </span>
          )}
          <ChevronDown size={15} aria-hidden className="people-chevron" />
        </button>
      </h2>
      {!closed && hint && <p className="people-group-hint">{hint}</p>}
      {!closed && (
        <ul id={id}>
          {group.people.map((p) => (
            <PersonRow key={p.employee_id} person={p} active={p.employee_id === activeId} pinned={pins?.includes(p.employee_id)} />
          ))}
        </ul>
      )}
    </section>
  );
}

/** What can be done with a conversation, behind "…" on its row. */
function RowMenu({ person: p, pinned, close }: { person: Person; pinned: boolean | undefined; close: () => void }) {
  const t = useT();
  const pin = useSetPinned(p.employee_id);
  const unread = useMarkUnread(p.employee_id);
  const archive = useSetArchived(p.employee_id, p.name);
  return (
    <div className="chat-menu">
      {pinned !== undefined && (
        <button
          type="button"
          onClick={() => {
            pin.mutate(!pinned);
            close();
          }}
        >
          {pinned ? <PinOff size={15} aria-hidden /> : <Pin size={15} aria-hidden />}
          <span className="truncate">{t(pinned ? "chatTools.unpin" : "chatTools.pin", { name: p.name })}</span>
        </button>
      )}
      {p.last_message && p.unread === 0 && (
        <button
          type="button"
          onClick={() => {
            unread.mutate(null);
            close();
          }}
        >
          <MailOpen size={15} aria-hidden />
          <span className="truncate">{t("chatTools.markUnread")}</span>
        </button>
      )}
      <button
        type="button"
        onClick={() => {
          archive.mutate(!p.archived);
          close();
        }}
      >
        {p.archived ? <ArchiveRestore size={15} aria-hidden /> : <Archive size={15} aria-hidden />}
        <span className="truncate">{t(p.archived ? "chatTools.unarchive" : "chatTools.archive")}</span>
      </button>
    </div>
  );
}

function PersonRow({ person: p, active, pinned }: { person: Person; active: boolean; pinned: boolean | undefined }) {
  const t = useT();
  const last = p.last_message;
  const waiting = p.activity.presence === "waiting_for_you";
  return (
    <li className="person-row">
      <Link to={`/chat/${p.employee_id}`} data-stop className={cx("person", active && "is-active", p.unread > 0 && "is-unread")} aria-current={active ? "page" : undefined}>
        <PersonAvatar id={p.employee_id} name={p.name} size="lg" activity={p.activity} unread={p.unread} />
        <span className="person-text">
          <span className="person-top">
            <span className="person-name truncate">{p.name}</span>
            <span className="person-role truncate" title={p.title}>
              {p.title}
            </span>
            {last && (
              <time className="person-time num" dateTime={last.created_at} title={formatDateTime(last.created_at)}>
                {rowTime(last.created_at)}
              </time>
            )}
          </span>
          <span className={cx("person-preview truncate", waiting && "tone-warn")}>
            {waiting ? (p.activity.reason ? backendLine(p.activity.reason) : presenceText(p.activity)) : !last && p.activity.presence === "working" ? t("chat.presence.working") : previewText(last)}
          </span>
        </span>
      </Link>
      <Popover label={t("chatTools.rowMenu", { name: p.name })} icon={Ellipsis}>
        {(close) => <RowMenu person={p} pinned={pinned} close={close} />}
      </Popover>
    </li>
  );
}
