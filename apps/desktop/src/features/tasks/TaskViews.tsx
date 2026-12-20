import { useEffect } from "react";
import { useNavigate } from "react-router";
import { Segmented } from "@/components/ui";
import { t } from "@/lib/i18n";

type TaskView = "list" | "board";

/** List or board: two views of the same tasks, switched in place. */
export function TaskViewSwitch({ current }: { current: TaskView }) {
  const navigate = useNavigate();
  return (
    <Segmented<TaskView>
      label={t("tasks.viewLabel")}
      value={current}
      options={[
        { value: "list", label: t("tasks.viewList") },
        { value: "board", label: t("tasks.viewBoard") },
      ]}
      onChange={(v) => {
        if (v !== current) void navigate(v === "board" ? "/board" : "/tasks");
      }}
    />
  );
}

/** True when a key press is meant for a field, a dialog or a menu rather than the page. */
export function typingElsewhere(e: KeyboardEvent): boolean {
  if (e.ctrlKey || e.metaKey || e.altKey || e.repeat) return true;
  const el = e.target instanceof Element ? e.target : null;
  if (el?.closest("input, textarea, select, [contenteditable=''], [contenteditable='true'], [role='menu'], [role='listbox']")) return true;
  return document.querySelector("dialog[open]") !== null;
}

/** C opens the new-task dialog on the task screens. */
export function useCreateKey(onCreate: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key.toLowerCase() !== "c" || e.shiftKey || typingElsewhere(e)) return;
      e.preventDefault();
      onCreate();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCreate]);
}
