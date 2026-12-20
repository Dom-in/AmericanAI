/**
 * The missing-tool popup's backend (src-tauri commands/prereqs.rs over
 * aai-projectkit install). The shapes are the popup's own `types.ts`, which
 * mirror the backend's serde JSON. Download is the owner's explicit, audited
 * approval of one exact install command; nothing installs by itself.
 * Created once at module level so its identity stays stable (the popup
 * reloads when `api` changes).
 */
import type { AssigneeOption, InstallRequest, InstallStatus, MissingPrereq, PrereqApi } from "@/features/prereq-popup/types";
import { call } from "./api";

export const prereqApi: PrereqApi = {
  listMissingPrereqs: () => call<MissingPrereq[]>("prereqs_list_missing"),
  requestInstall: (prereqId, assignee, acceptLicence) =>
    call<InstallRequest>("prereqs_request_install", { prereqId, assignee, acceptLicence }),
  installStatus: (requestId) => call<InstallStatus>("prereqs_install_status", { requestId }),
  dismissPrereq: (prereqId, until) => call<void>("prereqs_dismiss", { prereqId, until }),
  listAssignees: (prereqId) => call<AssigneeOption[]>("prereqs_list_assignees", { prereqId }),
  openDownloadPage: (prereqId) => call<void>("prereqs_open_download_page", { prereqId }),
};
