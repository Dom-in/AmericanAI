/**
 * The messenger layout the chat fills in: a column of people that can be resized and hidden
 * (Ctrl+B), open conversations as tabs in the title bar, the conversation itself, and an
 * optional panel on the right.
 *
 *   <ChatFrame people={<PeopleList />} peopleLabel="…" tabs={<ChatTabs />} tabsEnd={<ModelPicker />} panel={open && <Details />} panelLabel="…">
 *     <Thread />
 *   </ChatFrame>
 *
 * Each part scrolls by itself: give the scrolling element inside a slot `overflow: auto`.
 */
import { useLayoutEffect, type CSSProperties, type ReactNode } from "react";
import { ResizeHandle, useResizer } from "@/components/SplitView";
import { usePreferenceState } from "@/lib/queries";
import { TitleBarSlot } from "./titleBarSlot";

/** Keep in step with --people-w, --people-w-min and --people-w-max in styles/tokens.css. */
const PEOPLE = { defaultWidth: 280, minWidth: 220, maxWidth: 420 };

interface ChatFrameProps {
  people: ReactNode;
  peopleLabel: string;
  /** Open conversations; drawn in the title bar, starting where the conversation starts. */
  tabs?: ReactNode;
  /** Small controls for the open conversation, at the right end of the tabs. */
  tabsEnd?: ReactNode;
  /** Shown only while it is given. */
  panel?: ReactNode;
  panelLabel?: string;
  children: ReactNode;
}

export function ChatFrame({ people, peopleLabel, tabs, tabsEnd, panel, panelLabel, children }: ChatFrameProps) {
  const { preferences } = usePreferenceState();
  const hidden = preferences.nav_collapsed;
  const resizer = useResizer({ storageKey: "people", ...PEOPLE });

  // The title bar lines its tabs up with the conversation, so it has to know this width.
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.style.setProperty("--people-now", hidden ? "0px" : `${resizer.width}px`);
    return () => {
      root.style.removeProperty("--people-now");
    };
  }, [hidden, resizer.width]);

  return (
    <div className="frame" style={{ "--people-live": `${resizer.width}px` } as CSSProperties}>
      {(tabs || tabsEnd) && (
        <TitleBarSlot>
          <div className="slot-start">{tabs}</div>
          {tabsEnd && <div className="slot-end">{tabsEnd}</div>}
        </TitleBarSlot>
      )}
      {!hidden && (
        <>
          <section className="frame-people" aria-label={peopleLabel} data-route-focus="keep">
            {people}
          </section>
          <ResizeHandle resizer={resizer} />
        </>
      )}
      <div className="frame-main">{children}</div>
      {panel && (
        <aside className="frame-panel" aria-label={panelLabel}>
          {panel}
        </aside>
      )}
    </div>
  );
}
