/** Test fixtures only. Never imported by the popup itself. */
import type { AssigneeOption, InstallRequest, InstallStatus, MissingPrereq, PrereqApi } from "./types";

export const RUST: MissingPrereq = {
  id: "rust",
  name: "Rust",
  needed_by: "AmericasM's checks use cargo",
  package: "Rustlang.Rustup",
  publisher: "Rust Foundation",
  command: "winget install --id Rustlang.Rustup -e --source winget",
  recipe_source_url: "https://github.com/microsoft/winget-pkgs/tree/master/manifests/r/Rustlang/Rustup",
  winget_available: true,
  fallback_url: "https://rustup.rs/",
};

export const DOTNET: MissingPrereq = {
  id: "dotnet-sdk-8",
  name: ".NET 8 SDK",
  needed_by: "AmericasM's tools are built with dotnet",
  package: "Microsoft.DotNet.SDK.8",
  publisher: "Microsoft Corporation",
  command: "winget install --id Microsoft.DotNet.SDK.8 -e --source winget",
  recipe_source_url: "https://github.com/microsoft/winget-pkgs/tree/master/manifests/m/Microsoft/DotNet/SDK/8",
  winget_available: true,
};

export const NODE_NO_WINGET: MissingPrereq = {
  id: "node",
  name: "Node.js",
  needed_by: "the desktop app is built with pnpm",
  package: "OpenJS.NodeJS.LTS",
  publisher: "OpenJS Foundation",
  command: "winget install --id OpenJS.NodeJS.LTS -e --source winget",
  recipe_source_url: "https://github.com/microsoft/winget-pkgs/tree/master/manifests/o/OpenJS/NodeJS/LTS",
  winget_available: false,
  fallback_url: "https://nodejs.org/en/download",
};

export const ASSIGNEES: AssigneeOption[] = [
  { employee_id: "e-boss", name: "Ada", role_label: "CEO", is_boss: true, can_install: true },
  { employee_id: "e-dev", name: "Linus", role_label: "Engineer", is_boss: false, can_install: true },
  { employee_id: "e-res", name: "Grace", role_label: "Researcher", is_boss: false, can_install: false, reason: "workspace only" },
];

export const REQUEST: InstallRequest = {
  request_id: "req-1",
  prereq_id: "rust",
  assignee: { kind: "employee", employee_id: "e-dev" },
  accept_licence: true,
  requested_at: "2026-12-18T10:00:00Z",
};

export const status = (over: Partial<InstallStatus> = {}): InstallStatus => ({
  request_id: "req-1",
  prereq_id: "rust",
  state: "waiting",
  updated_at: "2026-12-18T10:00:01Z",
  ...over,
});

/** An adapter whose calls never settle, for rendering tests. */
export const pendingApi: PrereqApi = {
  listMissingPrereqs: () => new Promise(() => {}),
  requestInstall: () => new Promise(() => {}),
  installStatus: () => new Promise(() => {}),
  dismissPrereq: () => new Promise(() => {}),
  listAssignees: () => new Promise(() => {}),
  openDownloadPage: () => new Promise(() => {}),
};
