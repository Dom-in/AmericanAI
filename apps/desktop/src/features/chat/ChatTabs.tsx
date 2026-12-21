/** The open conversations, left to right, with the model in use at the far end. */
import { ArrowLeft, AppWindow, Cpu, PanelLeftOpen, Plus, X } from "lucide-react";
import { useEffect, useRef, type ReactNode } from "react";
import { Link } from "react-router";
import { IconButton, cx } from "@/components/ui";
import { useT } from "@/lib/i18n";
import type { Person } from "./people";
import { PersonAvatar } from "./PersonAvatar";
import { withoutTab } from "./stored";

interface Props {
  tabs: readonly Person[];
  activeId: string;
  onClose: (id: string) => void;
  onNew: () => void;
  peopleHidden: boolean;
  onShowPeople: () => void;
  children?: ReactNode;
}

export function ChatTabs({ tabs, activeId, onClose, onNew, peopleHidden, onShowPeople, children }: Props) {
  const t = useT();
  const strip = useRef<HTMLUListElement>(null);
  const nav = useRef<HTMLElement>(null);
  // Closing removes the focused tab; focus goes to the tab that takes its place (or "+") first, so it is never lost to the page.
  const close = (id: string) => {
    const focused = nav.current?.contains(document.activeElement) ?? false;
    const { next } = withoutTab(
      tabs.map((p) => p.employee_id),
      id,
    );
    if (focused) {
      const target = next ? strip.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(next)}"] > a`) : nav.current?.querySelector<HTMLElement>(":scope > .icon-btn");
      target?.focus();
    }
    onClose(id);
  };
  useEffect(() => {
    strip.current?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [activeId, tabs.length]);

  return (
    <header className="chat-head">
      <Link to="/chat?people=1" className="icon-btn chat-back" aria-label={t("chat.backToPeople")} title={t("chat.backToPeople")}>
        <ArrowLeft size={16} aria-hidden />
      </Link>
      {peopleHidden && <IconButton className="chat-show-people" icon={PanelLeftOpen} size={16} label={t("chat.showPeople")} onClick={onShowPeople} />}
      <nav ref={nav} className="chat-tabs" aria-label={t("chat.openChats")} data-route-focus="keep">
        <ul ref={strip}>
          {tabs.map((p) => {
            const active = p.employee_id === activeId;
            return (
              <li
                key={p.employee_id}
                data-tab={p.employee_id}
                className={cx("chat-tab", active && "is-active")}
                onAuxClick={(e) => {
                  if (e.button === 1) close(p.employee_id);
                }}
              >
                <Link
                  to={`/chat/${p.employee_id}`}
                  aria-current={active ? "page" : undefined}
                  title={`${p.name} · ${p.title}`}
                  onKeyDown={(e) => {
                    if (e.key === "Delete") {
                      e.preventDefault();
                      close(p.employee_id);
                    }
                  }}
                >
                  <PersonAvatar id={p.employee_id} name={p.name} size="sm" activity={active ? undefined : p.activity} unread={active ? 0 : p.unread} />
                  <span className="chat-tab-name truncate">{p.name}</span>
                  {active && <span className="chat-tab-role truncate">{p.title}</span>}
                </Link>
                <IconButton icon={X} size={13} label={t("chat.closeChat", { name: p.name })} onClick={() => close(p.employee_id)} />
              </li>
            );
          })}
        </ul>
        <IconButton icon={Plus} size={16} label={t("chat.openAnother")} onClick={onNew} />
      </nav>
      <div className="chat-head-end">{children}</div>
    </header>
  );
}

/** The agent app an employee answers through. Links to where that is chosen. */
export function AppInUse({ person, app }: { person: Person; app: string }) {
  const t = useT();
  const title = t("chat.answersThrough", { name: person.name });
  return (
    <Link to="/external-agents" className="chat-model" title={title}>
      <AppWindow size={15} aria-hidden />
      <span className="sr-only">{title}: </span>
      <span className="truncate">{app}</span>
    </Link>
  );
}

/** Which model answers. Links to where it is changed; there is no setting here that requests would ignore. */
export function ModelInUse({ person, model, now }: { person: Person; model: string | null; now: boolean }) {
  const t = useT();
  if (model === null) return null;
  return (
    <Link to={`/employees/${person.employee_id}`} className="chat-model" title={t(now ? "chat.modelNow" : "chat.modelFirst", { name: person.name })}>
      <Cpu size={15} aria-hidden />
      <span className="sr-only">{t(now ? "chat.modelNow" : "chat.modelFirst", { name: person.name })}: </span>
      <span className="truncate">{model}</span>
    </Link>
  );
}
