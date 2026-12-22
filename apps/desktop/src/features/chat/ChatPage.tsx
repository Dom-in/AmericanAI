/**
 * The messenger: people on the left, the open conversation on the right.
 * `/chat/<employee id>` opens the conversation with that employee, ready to type.
 */
import { ConverseButton } from "@/features/voice/ConverseButton";
import { Plug, UserPlus } from "lucide-react";
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { Skeleton, cx } from "@/components/ui";
import { SplitView } from "@/components/SplitView";
import { useCurrentCompany } from "@/lib/company";
import { useT } from "@/lib/i18n";
import { SaveAsButton } from "@/features/save-as/SaveAs";
import { useModels, useOrgView, useRun } from "@/lib/queries";
import { AppInUse, ChatTabs, ModelInUse } from "./ChatTabs";
import { Conversation, NoConversation } from "./Conversation";
import { modelName, useAnswersThrough, useChatList, useFirstModel } from "./data";
import { peopleOf, type Person } from "./people";
import { PeopleColumn } from "./PeopleColumn";
import { keepOldFollowUps, openTabs, peopleHidden, useStored, withTab, withoutTab } from "./stored";
import "./chat.css";

// The recap after an absence; loaded on first use so the chat start-up bundle stays small.
const AwayRecap = lazy(() => import("@/features/home/AwayRecap").then((m) => ({ default: m.AwayRecap })));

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
  // Messages this window once kept back go into the message box, unsent; the app now keeps waiting messages itself.
  useEffect(keepOldFollowUps, []);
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
        {!person.retired && <ConverseButton key={`voice-${person.employee_id}`} conversationId={person.employee_id} />}
        <HeaderModel key={person.employee_id} person={person} />
        <SaveAsButton key={`save-${person.employee_id}`} target={{ kind: "conversation", employeeId: person.employee_id }} name={person.name} compact />
      </ChatTabs>
      <Suspense fallback={null}>
        <div className="chat-away-recap">
          <AwayRecap />
        </div>
      </Suspense>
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
  if (now) return <ModelInUse person={person} model={modelName(models.data, now.model_id, now.account_id, now.provider)} now />;
  const shown = <ModelInUse person={person} model={first === null ? null : first === "automatic" ? t("chat.modelAutomatic") : first.name} now={false} />;
  // Practice mode answers nothing real: the way out is one click away. "Automatic" is practice
  // mode too while it is the only AI connected.
  const onlyPractice = (models.data?.length ?? 0) > 0 && (models.data ?? []).every((m) => m.provider === "mock");
  if (first === null || (first === "automatic" ? !onlyPractice : !first.practice)) return shown;
  return (
    <>
      {shown}
      <Link to={`/connect-ai/${person.employee_id}`} className="btn btn-primary btn-sm">
        <Plug size={14} aria-hidden />
        <span>{t("chat.connectReal")}</span>
      </Link>
    </>
  );
}

/** The usual hire dialog, opened in place. */
function AddPerson({ onClose }: { onClose: () => void }) {
  const { company } = useCurrentCompany();
  const org = useOrgView(company?.id ?? null);
  if (!company || !org.data) return null;
  return (
    <Suspense fallback={null}>
      <HireDialog companyId={company.id} org={org.data} onClose={onClose} then="chat" />
    </Suspense>
  );
}
