/** The Repositories route: the screen over the real Tauri commands (lib/api-repositories.ts). */
import { useNavigate } from "react-router";
import { repositoriesApi } from "@/lib/api-repositories";
import { toast } from "@/lib/toast";
import { useT } from "@/lib/i18n";
import { RepositoriesScreen } from "./RepositoriesScreen";

export function RepositoriesPage() {
  const navigate = useNavigate();
  const t = useT();
  return (
    <RepositoriesScreen
      api={repositoriesApi}
      // The prerequisite prompt (AppShell) offers installs for missing tools on its own.
      onInstallPrereq={(prereq) => toast("info", t("repositories.page.installHint", { name: prereq.name }))}
      onOpenTask={(taskId) => void navigate(`/tasks/${taskId}`)}
      cloneBase="C:\\Code"
    />
  );
}
