/**
 * The main assistant: the one conversation the owner talks to. It delegates
 * to companies, confirms what it sent where, and reports back when the work
 * ends, fails, needs the owner or has a plan ready. The sidebar lists the
 * assistant and every company as a conversation with its status.
 *
 * Without the backend commands the screen says so instead of pretending.
 */
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { ArrowRight, BotMessageSquare, Check, ExternalLink, Send, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Link, useNavigate } from "react-router";
import { Badge, Button, EmptyState, ErrorState, Skeleton, Spinner, Status, Switch, cx } from "@/components/ui";
import { Avatar } from "@/components/work";
import { hasBackend } from "@/lib/api";
import {
  ASSISTANT_MESSAGE_EVENT,
  assistantApi,
  type AssistantLink,
  type AssistantMessage,
  type AssistantThread,
  type DelegationView,
  type Proposal,
} from "@/lib/api-assistant";
import {
  ASSISTANT_UNAVAILABLE_TEXT,
  DELEGATION_KIND_LABEL,
  PROPOSAL_REASON,
  assistantStatus,
  companyConversations,
  countDelegations,
  delegationLook,
  delegationTarget,
  isAssistantUnavailable,
  linkTarget,
  mergeMessages,
  messageKindLook,
  openProposalCount,
  proposalDecision,
  proposalFor,
  sortDelegations,
  sortMessages,
} from "@/lib/assistant";
import { setCurrentCompanyId } from "@/lib/company";
import { formatRelative } from "@/lib/format";
import { useBriefing } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { Markdown } from "@/features/workspace/Markdown";
import "./assistant.css";

/**
 * Under the "work" prefix on purpose: every task, run and company event
 * refreshes "work", and those are the changes that move a delegation.
 */
const keys = {
  all: ["work", "assistant"] as const,
  thread: ["work", "assistant", "thread"] as const,
  delegations: ["work", "assistant", "delegations"] as const,
  proposals: ["work", "assistant", "proposals"] as const,
};

const refreshAll = (client: QueryClient) => client.invalidateQueries({ queryKey: keys.all });

/** New messages (reports above all) arrive as they are written. */
function useLiveMessages() {
  const client = useQueryClient();
  useEffect(() => {
    if (!hasBackend()) return;
    let disposed = false;
    let off: (() => void) | undefined;
    listen<AssistantMessage>(ASSISTANT_MESSAGE_EVENT, ({ payload }) => {
      client.setQueryData<AssistantThread>(keys.thread, (t) => (t && t.conversation.id === payload.conversation_id ? { ...t, messages: mergeMessages(t.messages, [payload]) } : t));
      void client.invalidateQueries({ queryKey: keys.delegations });
      void client.invalidateQueries({ queryKey: keys.proposals });
    })
      .then((stop) => (disposed ? stop() : (off = stop)))
      .catch(() => {
        // No live updates: the thread still refreshes after every send and every work event.
      });
    return () => {
      disposed = true;
      off?.();
    };
  }, [client]);
}

export function AssistantPage() {
  const thread = useQuery({ queryKey: keys.thread, queryFn: () => assistantApi.thread(), enabled: hasBackend() });
  const delegations = useQuery({ queryKey: keys.delegations, queryFn: () => assistantApi.delegations(), enabled: hasBackend() });
  const proposals = useQuery({ queryKey: keys.proposals, queryFn: () => assistantApi.proposals(false), enabled: hasBackend() });
  const [thinking, setThinking] = useState(false);
  useLiveMessages();

  const unavailable = isAssistantUnavailable(thread.error);
  const views = useMemo(() => delegations.data ?? [], [delegations.data]);
  const allProposals = useMemo(() => proposals.data ?? [], [proposals.data]);
  const counts = countDelegations(views, openProposalCount(allProposals));

  return (
    <div className="workspace assistant">
      <AssistantSidebar
        status={assistantStatus({ available: !unavailable && hasBackend(), paused: thread.data?.paused ?? false, thinking, counts })}
        delegations={views}
      />
      <section className="thread-pane" aria-label="Main assistant">
        {unavailable || !hasBackend() ? (
          <>
            <header className="thread-head">
              <h1>Main assistant</h1>
            </header>
            <div className="thread-empty">
              <EmptyState icon={BotMessageSquare} title={ASSISTANT_UNAVAILABLE_TEXT}>
                <p>When it is, you will talk to one assistant here. It hands each request to the right company, tells you what it sent where, and reports back when the work is done, fails or needs you.</p>
                <p>Until then, give work to a company from Tasks or Planning.</p>
              </EmptyState>
            </div>
          </>
        ) : thread.isPending ? (
          <Skeleton lines={5} />
        ) : thread.error || !thread.data ? (
          <div className="thread-empty">
            <ErrorState error={thread.error ?? new Error("No conversation")} title="The main assistant could not be opened" onRetry={() => void thread.refetch()} />
          </div>
        ) : (
          <ThreadView
            thread={thread.data}
            delegations={views}
            delegationsReady={delegations.isSuccess}
            delegationsError={delegations.error ?? proposals.error}
            proposals={allProposals}
            counts={counts}
            onThinking={setThinking}
          />
        )}
      </section>
    </div>
  );
}

// ---- sidebar ------------------------------------------------------------------------

function AssistantSidebar({ status, delegations }: { status: ReturnType<typeof assistantStatus>; delegations: DelegationView[] }) {
  const briefing = useBriefing();
  const navigate = useNavigate();
  const companies = useMemo(() => (briefing.data ? companyConversations(briefing.data, delegations) : []), [briefing.data, delegations]);
  const openWork = useMemo(() => sortDelegations(delegations.filter((d) => delegationLook(d).open)), [delegations]);

  return (
    <aside className="conv-list" aria-label="Conversations">
      <div className="conv-list-head">
        <h2>Conversations</h2>
      </div>
      <div className="conv-list-scroll">
        <ul>
          <li className="conv-row">
            <span className="conv-item assistant-conv is-active" aria-current="page">
              <span className="assistant-conv-icon" aria-hidden>
                <BotMessageSquare size={16} />
              </span>
              <span className="assistant-conv-text">
                <span className="truncate conv-title">Main assistant</span>
                <span className="conv-meta truncate">
                  <Status tone={status.tone}>{status.label}</Status>
                </span>
              </span>
            </span>
          </li>
        </ul>

        {openWork.length > 0 && (
          <>
            <h3 className="assistant-conv-group faint">Sent, not finished</h3>
            <ul>
              {openWork.map((d) => {
                const look = delegationLook(d);
                const target = delegationTarget({ ...d, state: look.state });
                return (
                  <li key={d.id} className="conv-row">
                    <Link to={target.to} className="conv-item" title={`${d.title}: ${d.status_detail || look.label}`}>
                      <span className="truncate conv-title">{d.title}</span>
                      <span className="conv-meta truncate">
                        <Status tone={look.tone}>
                          {look.label} · {d.company_name}
                        </Status>
                      </span>
                    </Link>
                  </li>
                );
              })}
            </ul>
          </>
        )}

        <h3 className="assistant-conv-group faint">Companies</h3>
        {briefing.isPending && <Skeleton lines={3} />}
        {briefing.error && <ErrorState compact error={briefing.error} />}
        {briefing.data && companies.length === 0 && <p className="conv-list-empty faint">No companies yet. Create one under Companies.</p>}
        <ul>
          {companies.map((c) => (
            <li key={c.id} className="conv-row">
              <button
                type="button"
                className="conv-item assistant-conv"
                title={`Open ${c.name}`}
                onClick={() => {
                  setCurrentCompanyId(c.id);
                  void navigate("/companies");
                }}
              >
                <Avatar name={c.name} size="sm" square />
                <span className="assistant-conv-text">
                  <span className="truncate conv-title">{c.name}</span>
                  <span className="conv-meta truncate">
                    <Status tone={c.status.tone}>{c.status.label}</Status>
                  </span>
                </span>
                {c.delegated > 0 && (
                  <Badge tone="accent" title={`${c.delegated} open request${c.delegated === 1 ? "" : "s"} from the assistant`}>
                    {c.delegated}
                  </Badge>
                )}
              </button>
            </li>
          ))}
        </ul>
      </div>
    </aside>
  );
}

// ---- thread -------------------------------------------------------------------------

interface ThreadProps {
  thread: AssistantThread;
  delegations: DelegationView[];
  delegationsReady: boolean;
  delegationsError: Error | null;
  proposals: Proposal[];
  counts: { open: number; needsOwner: number };
  onThinking: (thinking: boolean) => void;
}

function ThreadView({ thread, delegations, delegationsReady, delegationsError, proposals, counts, onThinking }: ThreadProps) {
  const client = useQueryClient();
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const [draft, setDraft] = useState("");
  const [pending, setPending] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ text: string; error: Error } | null>(null);

  const messages = useMemo(() => sortMessages(thread.messages), [thread.messages]);
  const byId = useMemo(() => new Map(delegations.map((d) => [d.id, d])), [delegations]);

  const send = useMutation({
    mutationFn: (text: string) => assistantApi.send(thread.conversation.id, text),
    onMutate: (text) => {
      setPending(text);
      setFailure(null);
      onThinking(true);
    },
    onSuccess: (outcome) => {
      client.setQueryData<AssistantThread>(keys.thread, (t) => (t ? { ...t, messages: mergeMessages(t.messages, [outcome.owner_message, ...outcome.replies]) } : t));
    },
    onError: (error, text) => setFailure({ text, error }),
    onSettled: async () => {
      setPending(null);
      onThinking(false);
      await refreshAll(client);
    },
  });

  const pause = useMutation({
    mutationFn: (paused: boolean) => assistantApi.setPause(paused),
    onSuccess: (paused) => client.setQueryData<AssistantThread>(keys.thread, (t) => (t ? { ...t, paused } : t)),
    onError: (e) => toast("error", "The switch could not be changed", e.message),
  });

  const busy = send.isPending;

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && stickRef.current) el.scrollTop = el.scrollHeight;
  }, [messages.length, pending, busy, failure]);

  const submit = () => {
    const text = draft.trim();
    if (!text || busy) return;
    stickRef.current = true;
    setDraft("");
    send.mutate(text);
  };

  return (
    <>
      <header className="thread-head">
        <div className="assistant-head-title">
          <h1>Main assistant</h1>
          {(counts.open > 0 || counts.needsOwner > 0) && (
            <span className="faint assistant-head-counts">
              {counts.open} in progress
              {counts.needsOwner > 0 && (
                <>
                  {" · "}
                  <span className="tone-warn">{counts.needsOwner} need{counts.needsOwner === 1 ? "s" : ""} you</span>
                </>
              )}
            </span>
          )}
        </div>
        <span title="When on, the assistant only proposes what to send; you confirm or dismiss each proposal.">
          <Switch checked={thread.paused} onChange={(v) => pause.mutate(v)} label="Pause automatic" disabled={pause.isPending} />
        </span>
      </header>

      {thread.paused && <div className="assistant-paused">Automatic is paused: the assistant proposes work and sends nothing until you confirm.</div>}

      <div
        className="thread-scroll"
        ref={scrollRef}
        onScroll={(e) => {
          const el = e.currentTarget;
          stickRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
        }}
      >
        <div className="thread-column">
          {delegationsError && <ErrorState compact error={delegationsError} title="The state of sent work could not be loaded" />}

          {messages.length === 0 && !pending && (
            <div className="thread-start">
              <EmptyState icon={BotMessageSquare} title="Tell the assistant what you need">
                <p>It decides which company should do it, sends the request and tells you where it went. When the work is finished, fails or needs you, it reports back here. Ask it how things are going at any time.</p>
                {thread.paused && <p>Automatic is paused, so it will propose each request for you to confirm.</p>}
              </EmptyState>
            </div>
          )}

          {messages.map((m) => (
            <MessageItem key={m.id} message={m} delegation={m.delegation_id ? byId.get(m.delegation_id) : undefined} delegationsReady={delegationsReady} proposals={proposals} />
          ))}

          {pending && (
            <article className="msg msg-user is-pending" aria-label="You">
              <header className="msg-head">
                <span className="msg-author">You</span>
                <span className="faint">sending</span>
              </header>
              <div className="msg-body msg-plain selectable">{pending}</div>
            </article>
          )}

          {busy && (
            <article className="msg msg-assistant is-streaming" aria-busy aria-label="Main assistant">
              <header className="msg-head">
                <span className="msg-author">Main assistant</span>
                <Spinner label="Working out what to do with this" />
              </header>
            </article>
          )}

          {failure && (
            <div className="thread-start-failure">
              <ErrorState error={failure.error} title={isAssistantUnavailable(failure.error) ? ASSISTANT_UNAVAILABLE_TEXT : "The message was not sent"} />
              <div className="thread-start-failure-actions">
                <Button
                  size="sm"
                  onClick={() => {
                    setDraft(failure.text);
                    setFailure(null);
                  }}
                >
                  Put my message back in the box
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setFailure(null)}>
                  Dismiss
                </Button>
              </div>
            </div>
          )}
        </div>
      </div>

      <Composer draft={draft} onDraft={setDraft} onSend={submit} busy={busy} paused={thread.paused} />
    </>
  );
}

function MessageItem({ message, delegation, delegationsReady, proposals }: { message: AssistantMessage; delegation: DelegationView | undefined; delegationsReady: boolean; proposals: Proposal[] }) {
  if (message.role === "owner") {
    return (
      <article className="msg msg-user" aria-label="You">
        <header className="msg-head">
          <span className="msg-author">You</span>
          <span className="faint">{formatRelative(message.created_at)}</span>
        </header>
        <div className="msg-body msg-plain selectable">{message.body}</div>
      </article>
    );
  }
  const look = delegation ? delegationLook(delegation) : undefined;
  const kind = messageKindLook(message.kind, look);
  const proposal = message.kind === "proposal" ? proposalFor(message, proposals) : null;
  // Links the delegation card already shows are not repeated.
  const links = message.links.filter((l) => l.kind !== "proposal" && !(delegation && ((l.kind === "task" && l.id === delegation.task_id) || (l.kind === "plan_session" && l.id === delegation.plan_session_id))));

  return (
    <article className={cx("msg msg-assistant", `assistant-msg-${kind.tone}`)} aria-label="Main assistant">
      <header className="msg-head">
        <span className="msg-author">Main assistant</span>
        {kind.label && <Badge tone={kind.tone}>{kind.label}</Badge>}
        <span className="faint">{formatRelative(message.created_at)}</span>
      </header>
      {message.body && (
        <div className="msg-body selectable">
          <Markdown text={message.body} />
        </div>
      )}
      {delegation ? <DelegationCard delegation={delegation} /> : message.delegation_id && delegationsReady ? <p className="faint assistant-note">The work this message is about is no longer listed.</p> : null}
      {message.kind === "proposal" && proposal && <ProposalCard proposal={proposal} />}
      {links.length > 0 && <MessageLinks links={links} />}
    </article>
  );
}

function MessageLinks({ links }: { links: AssistantLink[] }) {
  const navigate = useNavigate();
  return (
    <div className="assistant-links">
      {links.map((l) => {
        const to = linkTarget(l);
        if (l.kind === "company")
          return (
            <button
              key={`${l.kind}:${l.id}`}
              type="button"
              className="assistant-link"
              onClick={() => {
                setCurrentCompanyId(l.id);
                void navigate("/companies");
              }}
            >
              {l.label}
              <ArrowRight size={12} aria-hidden />
            </button>
          );
        if (to)
          return (
            <Link key={`${l.kind}:${l.id}`} to={to} className="assistant-link">
              {l.label}
              <ArrowRight size={12} aria-hidden />
            </Link>
          );
        return (
          <span key={`${l.kind}:${l.id}`} className="assistant-link is-static selectable" title={l.id}>
            {l.kind === "url" || l.kind === "pull_request" ? <ExternalLink size={12} aria-hidden /> : null}
            {l.label}
          </span>
        );
      })}
    </div>
  );
}

function DelegationCard({ delegation: d }: { delegation: DelegationView }) {
  const look = delegationLook(d);
  const target = delegationTarget({ ...d, state: look.state });
  return (
    <div className={cx("assistant-card", `assistant-card-${look.tone}`)}>
      <div className="assistant-card-head">
        <Avatar name={d.company_name} size="sm" square />
        <span className="assistant-card-company truncate">
          Sent to <strong>{d.company_name}</strong>
          <span className="faint"> · {DELEGATION_KIND_LABEL[d.kind] ?? d.kind}</span>
        </span>
        <Status tone={look.tone}>{look.label}</Status>
      </div>
      <div className="assistant-card-title">{d.title}</div>
      {d.status_detail && <div className="assistant-card-detail faint">{d.status_detail}</div>}
      <div className="assistant-card-foot">
        <span className="faint">{d.closed_at ? `Closed ${formatRelative(d.closed_at)}` : `Updated ${formatRelative(d.updated_at)}`}</span>
        <Link to={target.to} className="assistant-link">
          {target.label}
          <ArrowRight size={12} aria-hidden />
        </Link>
      </div>
    </div>
  );
}

function ProposalCard({ proposal }: { proposal: Proposal }) {
  const client = useQueryClient();
  const decide = useMutation({
    mutationFn: (confirm: boolean) => (confirm ? assistantApi.confirmProposal(proposal.id).then(() => undefined) : assistantApi.dismissProposal(proposal.id).then(() => undefined)),
    onSettled: () => refreshAll(client),
    onError: (e) => toast("error", "The proposal could not be decided", e.message),
  });
  const many = proposal.actions.length > 1;
  const decided = proposalDecision(proposal);
  return (
    <div className={cx("assistant-card", !decided && "assistant-card-warn")}>
      <div className="assistant-card-detail faint">{decided ?? PROPOSAL_REASON[proposal.reason] ?? "Confirm to send it."}</div>
      <ul className="assistant-proposal-list">
        {proposal.actions.map((a, i) => (
          <li key={i} className="assistant-card-head">
            <Avatar name={a.company_name} size="sm" square />
            <span className="assistant-card-company">
              <span className="assistant-card-title">{a.title}</span>
              <span className="faint">
                {" "}
                for <strong>{a.company_name}</strong> · {DELEGATION_KIND_LABEL[a.kind] ?? a.kind}
                {a.acceptance_criteria.length > 0 ? ` · ${a.acceptance_criteria.length} acceptance criteria` : ""}
              </span>
            </span>
          </li>
        ))}
      </ul>
      <div className="assistant-card-foot">
        <span className="faint">{proposal.decided_at ? `Decided ${formatRelative(proposal.decided_at)}` : `Proposed ${formatRelative(proposal.created_at)}`}</span>
        {!decided && (
          <span className="assistant-card-actions">
            <Button size="sm" variant="ghost" icon={X} onClick={() => decide.mutate(false)} busy={decide.isPending && decide.variables === false} disabled={decide.isPending}>
              Dismiss
            </Button>
            <Button size="sm" variant="primary" icon={Check} onClick={() => decide.mutate(true)} busy={decide.isPending && decide.variables === true} disabled={decide.isPending}>
              {many ? `Send all ${proposal.actions.length}` : `Send to ${proposal.actions[0]?.company_name ?? "the company"}`}
            </Button>
          </span>
        )}
      </div>
    </div>
  );
}

// ---- composer -------------------------------------------------------------------------

function Composer({ draft, onDraft, onSend, busy, paused }: { draft: string; onDraft: (t: string) => void; onSend: () => void; busy: boolean; paused: boolean }) {
  const ref = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [draft]);

  useEffect(() => {
    if (!busy) ref.current?.focus();
  }, [busy]);

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      onSend();
    }
  };

  return (
    <div className="composer">
      <div className="composer-box">
        <textarea
          ref={ref}
          className="composer-input"
          rows={1}
          value={draft}
          onChange={(e) => onDraft(e.target.value)}
          onKeyDown={onKeyDown}
          placeholder="Ask for something, or how things are going. Enter to send, Shift+Enter for a new line."
          aria-label="Message to the main assistant"
          maxLength={8000}
        />
        <Button variant="primary" icon={Send} onClick={onSend} disabled={busy || draft.trim() === ""} busy={busy}>
          Send
        </Button>
      </div>
      <div className="composer-foot faint">
        <span>{paused ? "Automatic is paused: requests are proposed, not sent." : "The assistant sends requests to companies on its own."}</span>
        <span>Reports arrive here when sent work ends or needs you.</span>
      </div>
    </div>
  );
}
