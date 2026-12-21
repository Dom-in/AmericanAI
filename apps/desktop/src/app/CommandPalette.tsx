import { CornerDownLeft, Search } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router";
import { Announcer } from "@/components/Announcer";
import { Kbd, cx } from "@/components/ui";
import { debouncedAnnouncer, resultCountText } from "@/lib/announce";
import { captureFocus } from "@/lib/focusReturn";
import { cycleIndex, filterCommands, groupBySection, paletteKey, type PaletteCommand } from "@/lib/palette";
import { usePreferenceState, useWorkCounts } from "@/lib/queries";
import { howToCommands, withHowTos } from "@/features/quick-search/howto";
import { useQuickSearch } from "@/features/quick-search/useQuickSearch";
import { useSearchCommands } from "@/features/search/useSearchCommands";
import { useAppActions } from "./actions";
import { NAV_AREAS, ROADMAP, hubById } from "./nav";
import { loadUsage, recentIds, recordUse, saveUsage, usageBoost, type Usage } from "./paletteUsage";
import { useT } from "@/lib/i18n";

interface Props {
  open: boolean;
  onClose: () => void;
  stopEngaged: boolean;
  onEngageStop: () => void;
  onRequestResume: () => void;
  onToggleSidebar: () => void;
  onShowShortcuts?: () => void;
}

export function CommandPalette({ open, onClose, stopEngaged, onEngageStop, onRequestResume, onToggleSidebar, onShowShortcuts }: Props) {
  const t = useT();
  const navigate = useNavigate();
  const actions = useAppActions();
  const { preferences, update } = usePreferenceState();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const [usage, setUsage] = useState<Usage>(loadUsage);
  const counts = useWorkCounts().data;

  const commands = useMemo<PaletteCommand[]>(() => {
    const darkNow = document.documentElement.dataset.theme !== "light";
    const act: PaletteCommand[] = [
      { id: "act-new-conversation", section: t("app.sectionActions"), title: t("app.newConversation"), shortcut: "Ctrl+N", keywords: "chat start", run: actions.writeToSomeone },
      { id: "act-add-account", section: t("app.sectionActions"), title: t("app.addAccount"), keywords: "provider api key connect", run: actions.openAddAccount },
      { id: "act-discover", section: t("app.sectionActions"), title: t("app.discoverAll"), keywords: "refresh test connection sync", run: () => void actions.discoverAll() },
      { id: "act-settings", section: t("app.sectionActions"), title: t("quickSearch.openSettings"), shortcut: "Ctrl+,", keywords: "preferences options", run: () => navigate("/settings") },
      { id: "act-theme", section: t("app.sectionActions"), title: darkNow ? t("app.lightTheme") : t("app.darkTheme"), keywords: "toggle theme appearance dark light", run: () => update({ theme: darkNow ? "light" : "dark" }) },
      ...(onShowShortcuts ? [{ id: "act-shortcuts", section: t("app.sectionActions"), title: t("app.shortcutsTitle"), shortcut: "Ctrl+/", keywords: "keys keyboard help hotkeys", run: onShowShortcuts }] : []),
      { id: "act-sidebar", section: t("app.sectionActions"), title: preferences.nav_collapsed ? t("app.showSectionList") : t("app.hideSectionList"), shortcut: "Ctrl+B", keywords: "sidebar navigation collapse expand", run: onToggleSidebar },
      stopEngaged
        ? { id: "act-resume", section: t("app.sectionActions"), title: t("app.releaseEmergencyStop"), keywords: "resume allow", run: onRequestResume }
        : { id: "act-stop", section: t("app.sectionActions"), title: t("app.engageEmergencyStop"), hint: t("app.haltsNow"), shortcut: "Ctrl+Shift+E", keywords: "halt kill panic", run: onEngageStop },
    ];
    // Plain actions: each only opens the screen where it is done.
    const create: PaletteCommand[] = [
      { id: "new-hire", section: t("app.sectionCreate"), title: t("quickSearch.hire"), keywords: "hire employee person agent add team", run: () => navigate("/employees") },
      { id: "new-task", section: t("app.sectionCreate"), title: t("quickSearch.newTask"), keywords: "create task work job", run: () => navigate("/tasks") },
      { id: "new-company", section: t("app.sectionCreate"), title: t("app.newCompany"), keywords: "create company organisation template", run: () => navigate("/companies/new") },
    ];
    const go: PaletteCommand[] = NAV_AREAS.map((a) => ({
      id: `go-${a.id}`,
      section: t("app.sectionGoTo"),
      title: a.label,
      hint: a.status === "planned" ? t("app.plannedPhase", { phase: a.phase, name: ROADMAP[a.phase]?.name ?? "" }) : a.hub === "home" || a.hub === "system" ? undefined : hubById(a.hub).label,
      keywords: a.keywords,
      run: () => navigate(a.path),
    }));
    return [...create, ...act, ...go];
    // `open` is a dependency so theme-dependent titles are recomputed each time the palette opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [actions, navigate, update, preferences.nav_collapsed, stopEngaged, onEngageStop, onRequestResume, onToggleSidebar, onShowShortcuts, open]);

  // Records come first: chats, then what the backend search found, then Marketplace apps and
  // skills, then the matching commands and areas. "How do I…?" answers join them (howto.ts).
  const search = useSearchCommands(query, open);
  const quick = useQuickSearch(query, open);
  const results = useMemo(() => {
    const now = Date.now();
    if (query.trim() !== "") {
      const found = [...quick.chats, ...search.commands, ...quick.market, ...filterCommands(commands, query, (c) => usageBoost(usage[c.id], now))];
      const matched = withHowTos(found, howToCommands(query, (to) => void navigate(to)), query);
      if (matched.length > 0) return matched;
      // Nothing matched: offer to ask the main assistant instead of a dead end.
      const question = query.trim();
      return [
        {
          id: "ask-assistant",
          section: t("app.sectionAsk"),
          title: t("app.askAssistant", { query: question }),
          run: () => navigate("/assistant", { state: { draft: question } }),
        },
      ];
    }
    // An empty query starts with what was used last and what is waiting, then everything else.
    const byId = new Map(commands.map((c) => [c.id, c]));
    const recent = recentIds(usage, 5, (id) => byId.has(id)).map((id) => ({ ...byId.get(id)!, id: `recent-${id}`, section: t("app.sectionRecent") }));
    const needs: PaletteCommand[] = [];
    if (counts?.pending_approvals) needs.push({ id: "needs-approvals", section: t("app.sectionNeedsYou"), title: t("app.approvalsWaiting", { count: counts.pending_approvals }), run: () => navigate("/reviews") });
    if (counts?.reviewing_tasks) needs.push({ id: "needs-review", section: t("app.sectionNeedsYou"), title: t("app.workToCheck", { count: counts.reviewing_tasks }), run: () => navigate("/reviews") });
    if (counts?.blocked_tasks) needs.push({ id: "needs-blocked", section: t("app.sectionNeedsYou"), title: t("app.tasksBlocked", { count: counts.blocked_tasks }), run: () => navigate("/tasks") });
    return [...recent, ...needs, ...commands];
  }, [commands, query, search.commands, quick, usage, counts, navigate, t]);
  const groups = useMemo(() => groupBySection(results), [results]);
  // Grouping can reorder relative to `results`; index against the rendered order.
  const ordered = useMemo(() => groups.flatMap((g) => g.commands), [groups]);

  // The palette unmounts when it closes, so focus is returned here rather than by the browser.
  useLayoutEffect(() => {
    const el = dialogRef.current;
    if (!open || !el) return;
    const restoreFocus = captureFocus();
    setQuery("");
    setActive(0);
    if (!el.open) el.showModal();
    el.querySelector<HTMLInputElement>(".palette-input")?.focus();
    return () => {
      if (el.open) el.close();
      restoreFocus();
    };
  }, [open]);

  // The result count is spoken once typing pauses.
  const [countAnnouncer] = useState(() => debouncedAnnouncer(400));
  useEffect(() => {
    if (!open) {
      countAnnouncer.cancel();
      return;
    }
    if (query.trim() === "") return;
    countAnnouncer.push(resultCountText(ordered.length));
  }, [open, query, ordered.length, countAnnouncer]);
  useEffect(() => () => countAnnouncer.cancel(), [countAnnouncer]);

  useEffect(() => setActive(0), [query]);

  useEffect(() => {
    listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active]);

  if (!open) return null;

  const runCommand = (command: PaletteCommand | undefined) => {
    if (!command) return;
    // Remember areas, actions and create commands (not search hits or one-off rows) for next time.
    const id = command.id.replace(/^recent-/, "");
    if (commands.some((c) => c.id === id)) {
      const next = recordUse(usage, id, Date.now());
      setUsage(next);
      saveUsage(next);
    }
    onClose();
    command.run();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-label={t("quickSearch.title")}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onMouseDown={(e) => e.target === dialogRef.current && onClose()}
    >
      <div className="palette-surface">
        <div className="palette-input-row">
          <Search size={15} aria-hidden />
          <input
            className="palette-input"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("quickSearch.placeholder")}
            role="combobox"
            aria-expanded
            aria-controls="palette-list"
            aria-activedescendant={ordered[active] ? `palette-${ordered[active].id}` : undefined}
            aria-label={t("app.command")}
            autoFocus
            spellCheck={false}
            onKeyDown={(e) => {
              const action = paletteKey(e);
              if (!action) return;
              e.preventDefault();
              if (action.kind === "move") setActive((i) => cycleIndex(i, action.delta, ordered.length));
              else if (action.kind === "run") runCommand(ordered[action.index ?? active]);
              // Tab switches the search scope between every company and the current one.
              else if (action.kind === "scope") search.cycleScope();
              // Esc and Ctrl+K close; global shortcuts are off while a dialog is open.
              else onClose();
            }}
          />
        </div>
        {search.scopeRow}
        <div className="palette-list" id="palette-list" role="listbox" aria-label={t("app.commands")} ref={listRef}>
          {ordered.length === 0 && <div className="palette-empty">{t("app.nothingMatches", { query })}</div>}
          {groups.map((group) => (
            <div key={group.section} role="group" aria-label={group.section}>
              <div className="palette-section">
                {group.section} <span className="palette-count">{group.commands.length}</span>
              </div>
              {group.commands.map((c) => {
                const index = ordered.indexOf(c);
                return (
                  <div
                    key={c.id}
                    id={`palette-${c.id}`}
                    role="option"
                    aria-selected={index === active}
                    aria-labelledby={`palette-${c.id}-title`}
                    aria-describedby={c.hint ? `palette-${c.id}-hint` : undefined}
                    className={cx("palette-item", c.long && "is-long", index === active && "is-active")}
                    onMouseMove={() => index !== active && setActive(index)}
                    onClick={() => runCommand(c)}
                  >
                    <span className="palette-title" id={`palette-${c.id}-title`}>
                      {c.title}
                    </span>
                    <span className="palette-hint" id={`palette-${c.id}-hint`}>
                      {c.hint}
                    </span>
                    {c.shortcut && <Kbd>{c.shortcut}</Kbd>}
                    {index === active ? <CornerDownLeft className="palette-enter" size={13} aria-hidden /> : index < 9 ? <span className="palette-ordinal" aria-hidden>{index + 1}</span> : <span className="palette-ordinal" aria-hidden />}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
        <div className="palette-foot">
          <span>
            <Kbd>↑</Kbd> <Kbd>↓</Kbd> {t("app.toMove")}
          </span>
          <span>
            <CornerDownLeft size={12} aria-hidden /> {t("app.toRun")}
          </span>
          <span>
            <Kbd>Ctrl</Kbd> <Kbd>1</Kbd>–<Kbd>9</Kbd> {t("app.toRunByNumber")}
          </span>
          <span>
            <Kbd>Tab</Kbd> {t("app.searchScope")}
          </span>
          <span>
            <Kbd>Esc</Kbd> {t("app.toClose")}
          </span>
        </div>
      </div>
      <Announcer />
    </dialog>
  );
}
