/**
 * The messenger: people on the left, the open conversation on the right.
 * `/chat/<employee id>` opens the conversation with that employee, ready to type.
 */
import { useQueryClient } from "@tanstack/react-query";
import { UserPlus } from "lucide-react";
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { Skeleton, cx } from "@/components/ui";
import { SplitView } from "@/components/SplitView";
import type { EmergencyStopState } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { useCurrentCompany } from "@/lib/company";
import { useT } from "@/lib/i18n";
import { useModels, useOrgView, useRun } from "@/lib/queries";
import { AppInUse, ChatTabs, ModelInUse } from "./ChatTabs";
import { Conversation, NoConversation } from "./Conversation";
import { useAnswersThrough, useChatList, useFirstModel } from "./data";
import { peopleOf, type Person } from "./people";
import { PeopleColumn } from "./PeopleColumn";
import { watchFollowUps } from "./queue";
import { openTabs, peopleHidden, useStored, withTab, withoutTab } from "./stored";
import "./chat.css";

const HireDialog = lazy(() => import("@/features/organisation/OrgPage").then((m) => ({ default: m.HireDialog })));

/** Whom to show first: the last open chat, else the newest conversation, else the first person. */
export function firstChat(people: readonly Person[], tabs: readonly string[]): string | null {
  const open = tabs.findLast((id) => people.some((p) => p.employee_id === id));
  if (open) return open;
  const newest = people.filter((p) => p.last_message).sort((a, b) => (a.last_message!.created_at < b.last_message!.created_at ? 1 : -1))[0];
  return (newest ?? people.find((p) => !p.retired))?.employee_id ?? null;
}

export function ChatPage() {
  const t = useT();
  const navigate = useNavigate();
  const { employeeId } = useParams();
  const [params] = useSearchParams();
  const list = useChatList();
  const client = useQueryClient();
  // Waiting messages go out when their reader is free, also while another screen is open.
  useEffect(() => watchFollowUps(client, () => client.getQueryData<EmergencyStopState>(queryKeys.emergencyStop)?.engaged ?? false), [client]);
  const [tabs, setTabs] = useStored(openTabs);
  const [hidden, setHidden] = useStored(peopleHidden);
  const [adding, setAdding] = useState(false);
  const search = useRef<HTMLInputElement>(null);

  const people = useMemo(() => (list.data ? peopleOf(list.data) : []), [list.data]);
  const person = people.find((p) => p.employee_id === employeeId) ?? null;
  const shownId = person?.employee_id;
  const open = useMemo(() => tabs.flatMap((id) => people.find((p) => p.employee_id === id) ?? []), [tabs, people]);

  const showList = params.get("people") === "1";
  const first = employeeId || showList ? null : firstChat(people, tabs);
  useEffect(() => {
    if (first) void navigate(`/chat/${first}`, { replace: true });
  }, [first, navigate]);
  useEffect(() => {
    if (shownId) setTabs((all) => withTab(all, shownId));
  }, [shownId, setTabs]);

  const close = (id: string) => {
    const { tabs: rest, next } = withoutTab(tabs, id);
    setTabs(rest);
    if (id === employeeId) void navigate(next ? `/chat/${next}` : "/chat?people=1");
  };
  const findSomeone = () => {
    setHidden(false);
    // The column may be hidden until this state lands.
    requestAnimationFrame(() => (search.current?.offsetParent ? search.current.focus() : void navigate("/chat?people=1")));
  };

  const column = (
    <PeopleColumn
      list={list.data}
      loading={list.isPending}
      error={list.error}
      onRetry={() => void list.refetch()}
      activeId={employeeId}
      searchRef={search}
      onAdd={() => (list.data?.companies.length === 0 ? void navigate("/welcome") : setAdding(true))}
      onHide={() => setHidden(true)}
    />
  );
  const detail = person ? (
    <>
      <ChatTabs tabs={open} activeId={person.employee_id} onClose={close} onNew={findSomeone} peopleHidden={hidden} onShowPeople={() => setHidden(false)}>
        <HeaderModel key={person.employee_id} person={person} />
      </ChatTabs>
      <Conversation key={person.employee_id} person={person} people={people} />
    </>
  ) : list.isPending ? (
    <div className="conversation-none">
      <Skeleton lines={4} />
    </div>
  ) : list.error ? null : people.length === 0 ? (
    <NoConversation
      title={t("chat.startTitle")}
      body={t("chat.startBody")}
      action={
        <Link to="/welcome" className="btn btn-primary">
          <UserPlus size={14} aria-hidden />
          <span>{t("chat.startAction")}</span>
        </Link>
      }
    />
  ) : employeeId ? (
    <NoConversation
      title={t("chat.notFoundTitle")}
      body={t("chat.notFoundBody")}
      action={
        <Link to="/chat" replace className="btn btn-primary">
          {t("chat.openRecent")}
        </Link>
      }
    />
  ) : (
    <NoConversation title={t("chat.pickTitle")} body={t("chat.pickBody")} />
  );

  return (
    <>
      <SplitView
        className={cx("chat", hidden && "is-people-hidden", employeeId ? "has-chat" : "has-list")}
        list={column}
        detail={detail}
        storageKey="chat-people"
        defaultWidth={296}
        minWidth={232}
        maxWidth={440}
        listLabel={t("chat.people")}
        detailLabel={t("chat.conversation")}
      />
      {adding && <AddPerson onClose={() => setAdding(false)} />}
    </>
  );
}

function HeaderModel({ person }: { person: Person }) {
  const t = useT();
  const first = useFirstModel(person.employee_id);
  const models = useModels();
  const run = useRun(person.activity.presence === "working" ? person.activity.run_id : null);
  const now = run.data?.run.current_model;
  const app = useAnswersThrough(person.employee_id);
  if (app === undefined) return null;
  if (app) return <AppInUse person={person} app={app} />;
  // While they work, the model that really answers (it can differ after a fallback).
  if (now) return <ModelInUse person={person} model={models.data?.find((m) => m.info.model_id === now.model_id)?.info.display_name ?? now.model_id} now />;
  return <ModelInUse person={person} model={first === null ? null : first === "automatic" ? t("chat.modelAutomatic") : first.name} now={false} />;
}

/** The usual hire dialog, opened in place. */
function AddPerson({ onClose }: { onClose: () => void }) {
  const { company } = useCurrentCompany();
  const org = useOrgView(company?.id ?? null);
  if (!company || !org.data) return null;
  return (
    <Suspense fallback={null}>
      <HireDialog companyId={company.id} org={org.data} onClose={onClose} />
    </Suspense>
  );
}
