import { useNavigate } from "react-router";
import { cx } from "@/components/ui";
import { t } from "@/lib/i18n";
import { useSystemInfo } from "@/lib/queries";
import { updateOf, versionMode, type UpdateState } from "./machine";
import { updateActions, useUpdateState } from "./store";
import { downloadPercent } from "./updates";
import "./updates.css";

/** Router state that tells Settings to bring the Updates panel into view. */
export const FOCUS_UPDATES = { focus: "updates" } as const;
/** The same section, at the programs below the app's own updates. */
export const FOCUS_PROGRAMS = { focus: "updates", part: "programs" } as const;

/** The status-bar version: plain text that opens Settings > Updates, or "vX → vY · Update" when one is found. */
export function VersionControl() {
  const system = useSystemInfo();
  const state = useUpdateState();
  const navigate = useNavigate();
  if (!system.data) return null;
  return <VersionControlView version={system.data.app_version} debug={system.data.debug_build} state={state} onOpenSettings={() => navigate("/settings", { state: FOCUS_UPDATES })} />;
}

/** Pure, so each state can be rendered without a backend. */
export function VersionControlView({ version, debug, state, onOpenSettings }: { version: string; debug: boolean; state: UpdateState; onOpenSettings: () => void }) {
  const mode = versionMode(state);
  const to = updateOf(state.phase)?.version ?? "";
  if (mode === "plain") {
    return (
      <button type="button" className="statusbar-link version-control num" onClick={onOpenSettings} title={t("updateBar.versionPlainHint", { version })}>
        v{version}
        {debug ? " dev" : ""}
      </button>
    );
  }
  const percent = state.phase.kind === "downloading" ? downloadPercent(state.phase.progress) : null;
  const label =
    mode === "update"
      ? t("updateBar.versionUpdate", { from: version, to })
      : mode === "downloading"
        ? `${t("updateBar.versionDownloading", { to })}${percent !== null ? ` ${percent}%` : "…"}`
        : mode === "ready"
          ? t("updateBar.versionReady", { to })
          : t("updateBar.versionInstalling", { to });
  const onClick = mode === "update" ? () => void updateActions.download() : mode === "ready" ? updateActions.openRestart : onOpenSettings;
  return (
    <button
      type="button"
      className={cx("version-control", "version-control-update", "num")}
      onClick={onClick}
      disabled={mode === "installing"}
      title={mode === "update" ? t("updateBar.versionUpdateHint", { version: to }) : undefined}
    >
      <span className="version-control-dot" aria-hidden />
      {label}
    </button>
  );
}
