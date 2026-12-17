import { CornerDownLeft, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router";
import { Kbd, cx } from "@/components/ui";
import { cycleIndex, filterCommands, groupBySection, type PaletteCommand } from "@/lib/palette";
import { usePreferenceState } from "@/lib/queries";
import { useAppActions } from "./actions";
import { NAV_AREAS, ROADMAP, hubById } from "./nav";

interface Props {
  open: boolean;
  onClose: () => void;
  stopEngaged: boolean;
  onEngageStop: () => void;
  onRequestResume: () => void;
  onToggleSidebar: () => void;
}

export function CommandPalette({ open, onClose, stopEngaged, onEngageStop, onRequestResume, onToggleSidebar }: Props) {
  const navigate = useNavigate();
  const actions = useAppActions();
  const { preferences, update } = usePreferenceState();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);

  const commands = useMemo<PaletteCommand[]>(() => {
    const darkNow = document.documentElement.dataset.theme !== "light";
    const act: PaletteCommand[] = [
      { id: "act-new-conversation", section: "Actions", title: "New conversation", shortcut: "Ctrl+N", keywords: "chat start", run: () => void actions.newConversation() },
      { id: "act-add-account", section: "Actions", title: "Add AI account", keywords: "provider api key connect", run: actions.openAddAccount },
      { id: "act-discover", section: "Actions", title: "Discover models on all accounts", keywords: "refresh test connection sync", run: () => void actions.discoverAll() },
      { id: "act-theme", section: "Actions", title: darkNow ? "Switch to light theme" : "Switch to dark theme", keywords: "toggle theme appearance dark light", run: () => update({ theme: darkNow ? "light" : "dark" }) },
      { id: "act-sidebar", section: "Actions", title: preferences.nav_collapsed ? "Show the section list" : "Hide the section list", shortcut: "Ctrl+B", keywords: "sidebar navigation collapse expand", run: onToggleSidebar },
      stopEngaged
        ? { id: "act-resume", section: "Actions", title: "Release emergency stop", keywords: "resume allow", run: onRequestResume }
        : { id: "act-stop", section: "Actions", title: "Engage emergency stop", hint: "Halts all model activity now", shortcut: "Ctrl+Shift+E", keywords: "halt kill panic", run: onEngageStop },
    ];
    const go: PaletteCommand[] = NAV_AREAS.map((a) => ({
      id: `go-${a.id}`,
      section: "Go to",
      title: a.label,
      hint: a.status === "planned" ? `Planned, phase ${a.phase} (${ROADMAP[a.phase]?.name ?? ""})` : a.hub === "home" || a.hub === "system" ? undefined : hubById(a.hub).label,
      keywords: a.keywords,
      run: () => navigate(a.path),
    }));
    return [...act, ...go];
    // `open` is a dependency so theme-dependent titles are recomputed each time the palette opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [actions, navigate, update, preferences.nav_collapsed, stopEngaged, onEngageStop, onRequestResume, onToggleSidebar, open]);

  const results = useMemo(() => filterCommands(commands, query), [commands, query]);
  const groups = useMemo(() => groupBySection(results), [results]);
  // Grouping can reorder relative to `results`; index against the rendered order.
  const ordered = useMemo(() => groups.flatMap((g) => g.commands), [groups]);

  useEffect(() => {
    const el = dialogRef.current;
    if (!el) return;
    if (open && !el.open) {
      setQuery("");
      setActive(0);
      el.showModal();
    }
    if (!open && el.open) el.close();
  }, [open]);

  useEffect(() => setActive(0), [query]);

  useEffect(() => {
    listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active]);

  if (!open) return null;

  const runCommand = (command: PaletteCommand | undefined) => {
    if (!command) return;
    onClose();
    command.run();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-label="Command palette"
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
            placeholder="Go to an area or run a command"
            role="combobox"
            aria-expanded
            aria-controls="palette-list"
            aria-activedescendant={ordered[active] ? `palette-${ordered[active].id}` : undefined}
            aria-label="Command"
            autoFocus
            spellCheck={false}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setActive((i) => cycleIndex(i, 1, ordered.length));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setActive((i) => cycleIndex(i, -1, ordered.length));
              } else if (e.key === "Enter") {
                e.preventDefault();
                runCommand(ordered[active]);
              } else if (e.ctrlKey && !e.altKey && !e.shiftKey && /^[1-9]$/.test(e.key)) {
                // Ctrl+1..9 runs the nth result directly.
                e.preventDefault();
                runCommand(ordered[Number(e.key) - 1]);
              }
            }}
          />
        </div>
        <div className="palette-list" id="palette-list" role="listbox" aria-label="Commands" ref={listRef}>
          {ordered.length === 0 && <div className="palette-empty">No command or area matches “{query}”.</div>}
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
                    className={cx("palette-item", index === active && "is-active")}
                    onMouseMove={() => index !== active && setActive(index)}
                    onClick={() => runCommand(c)}
                  >
                    <span className="palette-title">{c.title}</span>
                    <span className="palette-hint">{c.hint}</span>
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
            <Kbd>↑</Kbd> <Kbd>↓</Kbd> to move
          </span>
          <span>
            <CornerDownLeft size={12} aria-hidden /> to run
          </span>
          <span>
            <Kbd>Ctrl</Kbd> <Kbd>1</Kbd>–<Kbd>9</Kbd> to run by number
          </span>
          <span>
            <Kbd>Esc</Kbd> to close
          </span>
        </div>
      </div>
    </dialog>
  );
}
