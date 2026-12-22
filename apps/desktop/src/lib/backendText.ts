/**
 * Text the backend writes in English, shown in the chosen language.
 *
 * Most reasons, titles and error lines the app stores (why a task waits, why a run stopped, the
 * name of a task the app made itself) are English sentences kept in the database. The sentences
 * below are fixed: their wording is the code. Each one is matched here and replaced by a
 * translated `backend.*` message; the English stays available as the detail behind "Details".
 * Text that matches nothing (written by a person or an AI model, or new) is shown as it is.
 *
 * When the backend sends a code for one of these, read the code instead and drop the pattern.
 */
import type { AppEvent } from "./api";
import type { CheckProblem } from "./api-automation-checks";
import { formatDate, t } from "@/lib/i18n";
import { formatDateTime } from "./format";

export interface BackendText {
  /** What to show: translated when the text was recognised, otherwise the text itself. */
  text: string;
  /** The original English when `text` is a translation of it and says less; otherwise null. */
  detail: string | null;
  /** The `backend.*` key used, or null when the text was not recognised. */
  key: string | null;
}

/** `more`: `backend.*` keys of sentences to add after the first one. */
type Rule = [RegExp, (m: RegExpExecArray) => { key: string; params?: Record<string, string>; detail: boolean; more?: string[] }];

/** Prefixes the backend's error types put before the message. */
const PREFIX = /^(?:invalid input|conflict|permission denied|provider error|internal error|storage error|routing failed|planner model failed): /i;

/**
 * aai-router selection/types.rs ExclusionReason: why models were left out of a request, with what to
 * change. Most are the owner's own rules, so none of them may read as a fault or as "wait".
 */
const WHY_LEFT_OUT: [RegExp, string][] = [
  [/^(?:account disabled|model disabled by user|(?:account|model|provider .+) excluded by preferences)$/, "off"],
  [/^account reached its .+ monthly spend limit$/, "limit"],
  [/ paused after .+: needs the owner's attention$/, "attention"],
  [/^account in cooldown until | paused after .+ until /, "paused"],
  [/^a ChatGPT plan and an OpenAI API key never replace each other/, "choose"],
  [/^not in the employee's fallback chain$/, "chain"],
  [/^not eligible for this employee: /, "notAllowed"],
  [/^(?:estimated cost above the |pricing unknown )/, "cost"],
  [/^no .+ support$/, "ability"],
  [/^context window too small /, "size"],
  [/^already failed for this work$/, "failed"],
  [/^(?:account no longer exists|model no longer offered by its account)$/, "gone"],
  [/^(?:not a local model |account not in group |model tier above the allowed maximum )/, "rule"],
];

/** The reasons in ": 3 models excluded: <reason>; 2 excluded: <reason>", most common first, three at most. */
function whyNoFit(list: string): string[] {
  const keys = list
    .split(/(?:^: |; )\d+ (?:models? )?excluded: /)
    .map((reason) => WHY_LEFT_OUT.find(([re]) => re.test(reason))?.[1])
    .filter((k) => k !== undefined);
  return [...new Set(keys)].slice(0, 3).map((k) => `router.why.${k}`);
}

/** "22:51" in UTC, as the router writes it, on the owner's clock. */
function localTime(utc: string): string {
  const [h, m] = utc.split(":").map(Number);
  const d = new Date();
  d.setUTCHours(h ?? 0, m ?? 0, 0, 0);
  return formatDate(d, { hour: "2-digit", minute: "2-digit" });
}

/** aai-app automations/checks/source.rs `PROBLEMS`, in its order. */
const AUTOMATION_CHECK: readonly [string, CheckProblem][] = [
  ["nobody is assigned", "no_employee"],
  ["the employee may not read this", "not_allowed"],
  ["the employee has to ask before reading this", "ask_first"],
  ["the app's safety rules do not allow this", "refused"],
  ["it could not be reached", "unreachable"],
  ["it is not there", "missing"],
  ["the folder has too many files", "too_large"],
  ["the repository is not connected to this company", "repository_gone"],
  ["GitHub did not give the commits", "repository_failed"],
  ["the emergency stop is on", "stopped"],
  ["the pre-check timed out", "timed_out"],
];

/** Why a linked PC did not do a task (aai-app bridge/work, aai-workforce bridge_work/settle.rs). */
const DEVICE_WHY: [RegExp, string][] = [
  [/^its owner said no$/, "no"],
  [/^nobody answered there$/, "noAnswer"],
  [/^(?:it was taken back|the lease was taken back|taken back by the owner)$/, "taken"],
  [/^its owner stopped it$/, "ownerStopped"],
  [/^the time allowed without asking is over$/, "timeOver"],
  [/^(?:the emergency stop is on there|the owner engaged the emergency stop)$/, "emergency"],
  [/^the app was closed there$/, "appClosed"],
  [/^the computers are no longer linked$/, "unlinked"],
  [/^(?:the owner of that computer does not allow tasks|tasks are not set up on that computer)$/, "notAllowed"],
  [/^(?:its settings for this work were changed; its owner has to set it up again|its owner changed the settings for this work)$/, "changed"],
  [/^the folder chosen for this work is not there$/, "folder"],
  [/^it stopped answering \(disconnected or too slow\)$/, "lost"],
  [/^it could not be started there\b/, "notStarted"],
  [/^it declined the task$/, "declined"],
  [/^it gave the task back$/, "gaveBack"],
  [/^(?:invalid input: )?.+ cannot use tools, so it cannot work with files; /, "noTools"],
  [/^(?:invalid input: )?it is not known whether .+ can use tools; /, "toolsUnknown"],
];

/** "what (reason)": the reason says more, so it is shown when it is known. */
export function deviceWhy(why: string): string {
  const known = (s: string | undefined) => (s === undefined ? undefined : DEVICE_WHY.find(([re]) => re.test(s))?.[1]);
  const [, what, reason] = /^(.+?) \(([^()]+)\)$/s.exec(why) ?? [];
  const key = known(reason) ?? known(why) ?? known(what);
  return key ? t(`backend.device.${key}`) : why;
}

/** aai-runtime engine/lost.rs: what happened to the model, as its sentence starts. */
const LOST: Record<string, string> = {
  "cannot use tools": "lostNoTools",
  "wrote tool calls that could not be read": "lostBadToolCalls",
  "did not answer": "lostNoAnswer",
  "could not do this work": "lostFailed",
};

const RULES: Rule[] = [
  // aai-app boss_planner.rs, boss_app.rs: a boss who works in a coding app with the owner's sign-in
  [/^(.+) reached its limit until (.+)$/, (m) => ({ key: "bossApp.limitUntil", params: { app: m[1] ?? "", at: m[2] ?? "" }, detail: false })],
  [/^(.+) reached its limit$/, (m) => ({ key: "bossApp.limit", params: { app: m[1] ?? "" }, detail: false })],
  [/^(.+) is not signed in$/, (m) => ({ key: "bossApp.signedOut", params: { app: m[1] ?? "" }, detail: false })],
  [/^(.+) needs your permission to answer for this company first; allow it in Approvals$/, (m) => ({ key: "bossApp.needsApproval", params: { app: m[1] ?? "" }, detail: false })],
  [/^(.+) only opens in a terminal you drive, so it cannot plan or answer by itself; it cannot be the boss$/, (m) => ({ key: "bossApp.terminalOnly", params: { app: m[1] ?? "" }, detail: false })],
  [/^(.+) can work on tasks but cannot plan or answer by itself; it cannot be the boss$/, (m) => ({ key: "bossApp.noChat", params: { app: m[1] ?? "" }, detail: false })],
  [/^(.+?) cannot plan now: /, (m) => ({ key: "bossApp.cannotPlan", params: { app: m[1] ?? "" }, detail: true })],
  // aai-app ext_agents/handover.rs and backup.rs: a backup carries a task on at an agent app's limit
  [/^(.+) carries on until (.+)'s limit resets \(it resets at (\S+)\)$/, (m) => ({ key: "limit.handover", params: { to: m[1] ?? "", from: m[2] ?? "", time: formatDateTime(m[3] ?? "") }, detail: false })],
  [/^(.+) carries on until (.+)'s limit resets \(the vendor did not say when it resets\)$/, (m) => ({ key: "limit.handoverUnknown", params: { to: m[1] ?? "", from: m[2] ?? "" }, detail: false })],
  [/^(.+)'s limit has reset: it carries on with the work (.+) did$/, (m) => ({ key: "limit.back", params: { from: m[1] ?? "", to: m[2] ?? "" }, detail: false })],
  [/^(.+) cannot be a backup for (.+): (same_vendor|not_found|not_key_or_local|unknown_vendor|two_of_one_vendor)$/, (m) => ({ key: "limit.refused", params: { name: m[1] ?? "", why: t(`limitBackup.unusable.${m[3] ?? ""}`, { app: m[2] ?? "" }) }, detail: false })],
  // aai-app autopilot.rs: why a staffing gap was left for the owner
  [/^the hiring limit for this goal was reached$/, () => ({ key: "autopilot.limit", detail: false })],
  [/^no job profile fits this skill$/, () => ({ key: "autopilot.noProfile", detail: false })],
  [/^no connected model can run "(.+)"$/, (m) => ({ key: "autopilot.noModel", params: { job: m[1] ?? "" }, detail: false })],
  [/^no rated model is good enough for "(.+)"; rate a model, or hire it yourself on an unrated one$/, (m) => ({ key: "autopilot.unrated", params: { job: m[1] ?? "" }, detail: false })],
  [/^"(.+)" needs you to state a purpose and confirm your rights; hire it yourself$/, (m) => ({ key: "autopilot.needsPurpose", params: { job: m[1] ?? "" }, detail: false })],
  [/^the job profiles could not be read: /, () => ({ key: "autopilot.profilesUnreadable", detail: true })],
  // aai-workforce bridge_work, aai-app bridge/work: a task done on a linked PC
  [/^Handed to paired device "(.+)"$/, (m) => ({ key: "device.handed", params: { name: m[1] ?? "" }, detail: false })],
  [/^Returned from paired device "([^"]+)": (.+)$/s, (m) => ({ key: "device.returned", params: { name: m[1] ?? "", why: deviceWhy(m[2] ?? "") }, detail: true })],
  [/^Taken back from paired device "(.+)"$/, (m) => ({ key: "device.takenBack", params: { name: m[1] ?? "" }, detail: false })],
  [/^Done on paired device "(.+)"; awaiting review\./, (m) => ({ key: "device.done", params: { name: m[1] ?? "" }, detail: false })],
  [/^The work failed on paired device "([^"]+)": (.+)$/s, (m) => ({ key: "device.failed", params: { name: m[1] ?? "", why: deviceWhy(m[2] ?? "") }, detail: true })],
  [/^([^\n]{1,64}) asks this computer to do a task$/, (m) => ({ key: "device.asks", params: { name: m[1] ?? "" }, detail: false })],
  ...DEVICE_WHY.map(([re, key]): Rule => [re, () => ({ key: `device.${key}`, detail: false })]),
  // aai-router selection/types.rs CircuitOpen and AccountCoolingDown: what the owner can do comes before the general sentence
  [new RegExp(`^all options exhausted: (?:.*; )?[^;]*? on "([^"]+)": account paused after rejected credentials: needs the owner's attention`), (m) => ({ key: "router.badKey", params: { name: m[1] ?? "" }, detail: true })],
  [new RegExp(`^all options exhausted: (?:.*; )?[^;]*? on "([^"]+)": account (?:in cooldown|paused after [a-z ]+) until (\\d\\d:\\d\\d) UTC`), (m) => ({ key: "router.resting", params: { name: m[1] ?? "", time: localTime(m[2] ?? "") }, detail: true })],
  // aai-app overlap.rs: why a task waits for another one
  [/^Waits for "(.+?)": .*It starts when that work ends\.$/s, (m) => ({ key: "wait.overlap", params: { name: m[1] ?? "" }, detail: true })],
  [/^Waited for "(.+?)", which has ended, but cannot start yet: /, (m) => ({ key: "wait.overlapRetry", params: { name: m[1] ?? "" }, detail: true })],
  [/^Waited for another task when everything was stopped\./, () => ({ key: "wait.overlapOwner", detail: false })],
  // aai-router fallback/plan.rs OptionsExhausted / NoEligibleOption
  [/^all options exhausted: no models are registered/, () => ({ key: "router.noModels", detail: false })],
  [/^all options exhausted\b/, () => ({ key: "router.exhausted", detail: true })],
  [/^no eligible option, waiting for the owner\b/, () => ({ key: "router.notAllowed", detail: true })],
  // aai-router selection/types.rs: a request that is not work, for example drafting a plan
  [/^no model can serve this request: no models are registered/, () => ({ key: "router.noModels", detail: false })],
  [/^no model can serve this request\b(.*)$/s, (m) => ({ key: "router.noFit", detail: true, more: whyNoFit(m[1] ?? "") })],
  // aai-planner service/draft.rs
  [/^the model produced no valid output in \d+ attempt/, () => ({ key: "plan.noValidOutput", detail: true })],
  // aai-app automations/model.rs
  [/^the model chosen for this automation is not available: /, () => ({ key: "autoCheck.modelWaits", detail: true })],
  // aai-app automations/checks: the look made while a choice is saved, and the later ones
  ...AUTOMATION_CHECK.map(([sentence, key]): Rule => [new RegExp(`^(?:the first check did not work|pre-check failed): ${sentence}`), () => ({ key: `autoCheck.${key}`, detail: true })]),
  // aai-workforce dispatch.rs: why a task waits or stopped
  [/^Waiting for a person to approve `([^`]+)`$/, (m) => ({ key: "wait.approve", params: { what: m[1] ?? "" }, detail: false })],
  // aai-runtime engine/approval.rs: the same wait, as the run says it
  [/^waiting for a person to approve `([^`]+)` \(approval [\w-]+\)$/, (m) => ({ key: "wait.approve", params: { what: m[1] ?? "" }, detail: false })],
  [/^Work did not continue: (.+)$/s, (m) => ({ key: "start.notContinued", params: { why: backendLine(m[1]) }, detail: true })],
  [/^Waiting for a person to approve an action$/, () => ({ key: "wait.approveAction", detail: false })],
  // aai-app ext_agents/work.rs: the start of an AI app waits for the owner
  [/^Waiting for a person to approve running [\w.-]+: /, () => ({ key: "wait.approveApp", detail: true })],
  // The same file: work an AI app could not start
  [/^the owner has not allowed this employee to change files$/, () => ({ key: "perm.files", detail: false })],
  [/^([\w.-]+) on this computer is too old to keep its changes inside the work folder \(/, (m) => ({ key: "start.appTooOld", params: { app: m[1] ?? "" }, detail: true })],
  [/^[\w.-]+ finished; its changes await review$/, () => ({ key: "wait.outsideWork", detail: false })],
  // aai-app work.rs GOES_ROUND
  [/^it was started again several times and each time came back to wait for an approval without doing anything\b/, () => ({ key: "start.goesRound", detail: false })],
  [/^waiting for your answer$/, () => ({ key: "wait.answer", detail: false })],
  // aai-runtime engine/lost.rs: the only usable model failed and no other can take over
  [/^(.+?) on "([^"]+)" (cannot use tools|wrote tool calls that could not be read|did not answer|could not do this work)\b.*? no other model can take it over\./s, (m) => ({ key: `run.${LOST[m[3] ?? ""] ?? "lostFailed"}`, params: { model: m[1] ?? "", provider: m[2] ?? "" }, detail: true })],
  // aai-runtime engine/run_loop.rs EMPTY_ANSWER
  [/^the AI answered with nothing, also when asked again$/, () => ({ key: "run.emptyAnswer", detail: false })],
  [/^the agent run failed$/, () => ({ key: "run.failed", detail: false })],
  [/^the agent reported a blocker$/, () => ({ key: "run.blocker", detail: false })],
  [/^Paused: \S/, () => ({ key: "wait.paused", detail: true })],
  // A pause with no reason of its own: nothing more to show.
  [/^Paused:\s*$/, () => ({ key: "wait.paused", detail: false })],
  [/^Work finished; awaiting verification of acceptance criteria$/, () => ({ key: "wait.verify", detail: false })],
  // The rest is the task's own error: kept as the detail.
  [/^Work finished, but \S/, () => ({ key: "wait.finishedBut", detail: true })],
  // aai-app left_assignee.rs: the task's employee is retired or suspended
  [/^(.+) is (retired|suspended) and cannot start work; assign someone else or bring them back$/, (m) => ({ key: `start.${m[2]}`, params: { name: m[1] ?? "" }, detail: false })],
  // The same file: a held action of theirs can only be denied
  [/^(.+) is (retired|suspended), so this action cannot run; deny it$/, (m) => ({ key: `deny.${m[2]}`, params: { name: m[1] ?? "" }, detail: false })],
  // aai-app team_chat/replies.rs: why an answer stopped or waits, and a reply that never began
  [/^The reply did not start$/, () => ({ key: "reply.notStarted", detail: false })],
  [/^the run failed$/, () => ({ key: "run.failed", detail: false })],
  [/^paused$/, () => ({ key: "reply.paused", detail: false })],
  [/^an action waits for your decision$/, () => ({ key: "wait.approveAction", detail: false })],
  [/^blocked; it needs your help$/, () => ({ key: "reply.blocked", detail: false })],
  [/^no model is available$/, () => ({ key: "wait.model", detail: false })],
  [/^interrupted$/, () => ({ key: "reply.interrupted", detail: false })],
  // aai-app team_chat/view.rs and replies.rs: a reply whose task was cancelled, an answer held back
  [/^its task was cancelled$/, () => ({ key: "reply.cancelled", detail: false })],
  [/^the answer was not posted: too many messages in a short time; it is in the run$/, () => ({ key: "reply.notPosted", detail: false })],
  // src-tauri commands/system.rs, lifecycle/mod.rs: how the emergency stop was turned on
  // (aai-app emergency_stop.rs adds "; recorded late, engaged at <time>" when it was written later)
  [/^engaged from the desktop app(;.*)?$/s, (m) => ({ key: "stop.fromApp", detail: m[1] !== undefined })],
  [/^engaged from the tray menu(;.*)?$/s, (m) => ({ key: "stop.fromTray", detail: m[1] !== undefined })],
  // aai-comms notification/mapping.rs and aai-app emergency_stop.rs
  [/^Emergency stop activated$/, () => ({ key: "stop.title", detail: false })],
  [/^Emergency stop engaged: all agent activity halted$/, () => ({ key: "stop.body", detail: false })],
  [/^Work resumed after emergency stop$/, () => ({ key: "stop.resumed", detail: false })],
  // aai-app emergency_stop.rs: the resume event's own line
  [/^Emergency stop released$/, () => ({ key: "stop.released", detail: false })],
  // aai-router error.rs: a request outside a run (a plan, the assistant) cut off by the stop
  [/^(?:permission denied: )?everything was stopped, so the request to the model was ended$/, () => ({ key: "stop.requestEnded", detail: false })],
  // aai-gateway error.rs ProviderError::Server
  [/^provider overloaded or server error \(\d+\): /, () => ({ key: "provider.fault", detail: true })],
  // aai-app safety/pauses.rs and aai-workforce pause.rs: work held by a pause
  [/^(?:Work on ".*" is held: |Held by an owner pause: )?(employee|department|company) paused by the owner: (.+)$/is, (m) => ({ key: `pause.${(m[1] ?? "").toLowerCase()}`, params: { reason: m[2] ?? "" }, detail: false })],
  // aai-app dev_workspaces.rs, aai-git worktree.rs: a task's work folder
  [/^an employee is working on this task; stop the work first$/, () => ({ key: "folder.working", detail: false })],
  // aai-app repos/company.rs: a repository is removed from the app
  [/^"(.+)" is still running in this repository; stop it first$/, (m) => ({ key: "folder.actionRuns", params: { name: m[1] ?? "" }, detail: false })],
  [/^something is running in this folder; stop it first$/, () => ({ key: "folder.running", detail: false })],
  [/^the emergency stop is on; nothing is deleted until you release it$/, () => ({ key: "folder.stopped", detail: false })],
  [/^the folder changed since you looked at it, so nothing was deleted\b/, () => ({ key: "folder.changed", detail: false })],
  [/^this folder holds commits that are on no branch \(([^)]+)\)/, (m) => ({ key: "folder.looseCommits", params: { commit: m[1] ?? "" }, detail: false })],
  [/^the workspace's folder is no longer on this computer$/, () => ({ key: "folder.gone", detail: false })],
  [/ was replaced by a link to another place, so the app does not touch it$/, () => ({ key: "folder.link", detail: true })],
  // aai-extagent paths.rs: the task's folder is not where this company keeps them, for example after the data was moved
  [/^path refused: .+: outside the company's worktree folder /s, () => ({ key: "folder.outside", detail: true })],
  [/^a program still uses this folder, so nothing was deleted\b/, () => ({ key: "folder.inUse", detail: true })],
  [/^some files of the folder could not be deleted\b/, () => ({ key: "folder.leftOver", detail: true })],
  // aai-comms notification/mapping.rs: titles, "<title>" or "<title>: <name>"
  ...(
    [
      ["Task completed", "notify.taskDone"],
      ["Task failed", "notify.taskFailed"],
      ["Task blocked", "notify.taskBlocked"],
      ["Approval needed", "notify.approval"],
      ["Agent failed", "notify.agentFailed"],
      ["Agent blocked", "notify.agentBlocked"],
      ["Agent resumed", "notify.agentResumed"],
      ["Agent switched model", "notify.switched"],
      ["Account unavailable", "notify.accountDown"],
      ["Usage limit reached", "notify.accountLimit"],
      ["Account rate limited", "notify.accountSlow"],
      ["An agent escalated to you", "notify.asksYou"],
      ["An agent asked for help", "notify.asksHelp"],
      ["Automation needs your answer", "notify.automationAsks"],
      ["Automation still waiting for your answer", "notify.automationWaits"],
      ["Project completed", "notify.projectDone"],
    ] as const
  ).map(([title, key]): Rule => [new RegExp(`^${title}(?:: ([^\\n]+))?$`), (m) => (m[1] ? { key: "notify.named", params: { title: t(`backend.${key}`), name: taskTitle(m[1]) }, detail: false } : { key, detail: false })]),
  [/^([^\n]{1,80}) switching model: /, (m) => ({ key: "notify.switching", params: { name: m[1] ?? "" }, detail: true })],
  [/^([^\n]{1,80}) paused; progress saved$/, (m) => ({ key: "notify.pausedSaved", params: { name: m[1] ?? "" }, detail: false })],
  [/^([^\n]{1,80}) was interrupted; progress saved$/, (m) => ({ key: "notify.interruptedSaved", params: { name: m[1] ?? "" }, detail: false })],
  // aai-gateway requests.rs publish_health: the line is written in lower case
  [/^account "(.+)" is now unavailable$/i, (m) => ({ key: "notify.accountIsDown", params: { name: m[1] ?? "" }, detail: false })],
  [/^account "(.+)" is now degraded$/i, (m) => ({ key: "notify.accountIsSlow", params: { name: m[1] ?? "" }, detail: false })],
  // aai-gateway error.rs: why a request to an AI service failed
  [/^authentication failed: /, () => ({ key: "ai.keyRejected", detail: true })],
  [/^rate limited(?: \(retry after \d+s\))?$/, () => ({ key: "ai.rateLimited", detail: true })],
  [/^quota or credit exhausted: /, () => ({ key: "ai.noCredit", detail: true })],
  [/^network error: /, () => ({ key: "ai.notReached", detail: true })],
  // aai-backup error.rs, seen when a backup is checked or restored
  // Messages saved before 0.1.5 say AmericanAI where they now say RivoBot.
  [/^not (?:a RivoBot|an AmericanAI) backup archive: /, () => ({ key: "backup.notArchive", detail: true })],
  // aai-app backups/mod.rs and export.rs
  [/ is not a backup file$/, () => ({ key: "backup.notFound", detail: true })],
  [/ is not an existing folder$/, () => ({ key: "backup.noFolder", detail: true })],
  [/ already exists; nothing was overwritten$/, () => ({ key: "backup.exists", detail: true })],
  [/^(?:the archive is (?:truncated|corrupt|missing)\b|checksum mismatch for |the archive contains an entry|invalid manifest: |unsafe archive entry |database check failed: |the encrypted archive failed authentication)/, () => ({ key: "backup.damaged", detail: true })],
  [/^wrong passphrase$/, () => ({ key: "backup.wrong", detail: false })],
  [/^the archive is encrypted; a passphrase is required$/, () => ({ key: "backup.needs", detail: false })],
  [/^(?:the backup was made by a newer version of (?:RivoBot|AmericanAI)|unsupported archive format version )/, () => ({ key: "backup.newer", detail: true })],
  [/^a staged restore is already pending /, () => ({ key: "backup.pending", detail: true })],
  [/^restore confirmation rejected: /, () => ({ key: "backup.expired", detail: true })],
  // aai-backup restore.rs (a warning of the plan) and aai-app backups/startup.rs (notices at the start)
  [/^data root .+ was backed up without content matching /, () => ({ key: "backup.skipped", detail: true })],
  [/^The restore you staged was not applied because the staged data could not be trusted /, () => ({ key: "backup.unusable", detail: true })],
  [/^The restore you staged could not be applied and was undone;/, () => ({ key: "backup.undone", detail: true })],
  [/^The restore you staged could not be applied; your data was not changed\./, () => ({ key: "backup.failed", detail: true })],
  // aai-comms notification/mapping.rs: a text an employee read tries to give it orders
  [/^A text tried to give orders$/, () => ({ key: "orders.title", detail: false })],
  [/^([^\n]{1,80}?) read something that tries to give AI employees orders \(/, (m) => ({ key: "orders.body", params: { name: m[1] ?? "" }, detail: true })],
  // aai-runtime run_loop.rs: an agent_resumed summary
  [/^([^\n:]{1,80}) resumed work: ([^\n]+)/, (m) => ({ key: "notify.resumedTask", params: { name: m[1] ?? "", task: taskTitle(m[2] ?? "") }, detail: true })],
  // aai-workforce: an agent_completed summary, "<name> completed: <task>" (the bell's body)
  [/^([^\n:]{1,80}) completed: ([^\n]+)/, (m) => ({ key: "notify.finished", params: { name: m[1] ?? "", task: taskTitle(m[2] ?? "") }, detail: true })],
  // aai-security grants/evaluate.rs: why an action was held, as the audit log has it
  [/^no standing or run permission covers this exact action$/, () => ({ key: "perm.none", detail: false })],
  [/^this work was delegated by employee \S+, who has no permission for this action;/, () => ({ key: "perm.asker", detail: true })],
  [/^\S+ actions at \w+ risk need a person's approval every time;/, () => ({ key: "perm.always", detail: true })],
  // aai-org service/employees.rs
  [/^Updated details of ([^\n]+) \([^\n]+\)$/, (m) => ({ key: "audit.details", params: { name: m[1] ?? "" }, detail: true })],
  // aai-app extensions/grants.rs: the list the person saw is no longer true
  [/^what comes into effect with this has changed; look at the list again$/, () => ({ key: "perm.listChanged", detail: false })],
  // aai-app jobs/kept_rules.rs: the approval rule of a job counts again after an update
  [/^the approval rule of the job this employee was hired for counts again$/, () => ({ key: "jobRules.again", detail: false })],
  [/^Employees ask you first, as their job says$/, () => ({ key: "jobRules.restoredTitle", detail: false })],
  [/^An earlier version did not keep to it\. Now they do: (.+)$/s, (m) => ({ key: "jobRules.restoredBody", params: { names: m[1] ?? "" }, detail: false })],
  [/^Decide when these employees ask you$/, () => ({ key: "jobRules.unclearTitle", detail: false })],
  [/^The job they were hired for is gone, .+ before every change: (.+)$/s, (m) => ({ key: "jobRules.unclearBody", params: { names: m[1] ?? "" }, detail: false })],
];

/** "Waiting for an available model: <why>" (aai-workforce dispatch.rs). */
/**
 * aai-budget model.rs BlockReason. Not in RULES: an employee can write the same words as the reason
 * it is blocked or failed, so these are used only where the caller knows that the app wrote the text.
 */
const SPENDING: Rule[] = [
  [/^(?:the employee's|the company's) \w+ cap of .+ is reached: /, () => ({ key: "budget.reached", params: { page: t("nav.area.budgets.label") }, detail: true })],
  [/^(?:the employee's|the company's) \w+ money cap cannot be checked: /, () => ({ key: "budget.unpriced", params: { page: t("nav.area.budgets.label"), models: t("nav.area.models.label") }, detail: true })],
  [/^this task has spent .+; you asked to be told at /, () => ({ key: "budget.checkIn", detail: true })],
];

/**
 * Who holds the work, when the caller knows it from the state: `"task"` for a task that waits (the
 * app's reason starts with "Waiting for an available model: "; anything else may be the employee's
 * question), `"run"` for a run that waits for resources. Leave it out for blocked or failed work.
 */
export type Waits = "task" | "run";

const WAITING_FOR_MODEL = /^Waiting for an available model(?::\s*(.*))?$/s;

function translate(text: string, rules: readonly Rule[] = RULES): { key: string; text: string; detail: boolean } | null {
  let body = text;
  while (PREFIX.test(body)) body = body.replace(PREFIX, "");
  for (const [re, pick] of rules) {
    const m = re.exec(body);
    if (m) {
      const r = pick(m);
      const first = t(`backend.${r.key}`, r.params ?? {});
      return { key: r.key, text: [first, ...(r.more ?? []).map((k) => t(`backend.${k}`))].join(" "), detail: r.detail };
    }
  }
  return null;
}

/** The text to show for a reason, error line or status the backend wrote. Never throws. */
export function backendText(raw: string | null | undefined, waits?: Waits): BackendText {
  const text = (raw ?? "").trim();
  if (!text) return { text: "", detail: null, key: null };
  const waiting = WAITING_FOR_MODEL.exec(text);
  if (waiting) {
    const why = (waiting[1] ?? "").trim();
    const inner = why ? (waits && translate(why, SPENDING)) || translate(why) : null;
    if (inner) {
      return { text: t("backend.wait.modelBecause", { reason: inner.text }), detail: text, key: "wait.modelBecause" };
    }
    return { text: t("backend.wait.model"), detail: why ? text : null, key: "wait.model" };
  }
  const hit = (waits === "run" && translate(text, SPENDING)) || translate(text);
  if (!hit) return { text, detail: null, key: null };
  return { text: hit.text, detail: hit.detail ? text : null, key: hit.key };
}

/** Shorthand: only the text to show. */
export function backendLine(raw: string | null | undefined, waits?: Waits): string {
  return backendText(raw, waits).text;
}

/** The `waits` of a task or a run, from its status. */
export const taskWaits = (status: string): Waits | undefined => (status === "waiting" ? "task" : undefined);
export const runWaits = (status: string): Waits | undefined => (status === "waiting_for_resources" ? "run" : undefined);

/** Titles of tasks the app creates itself (aai-app team_chat/replies.rs), by their stored English. */
const TASK_TITLES: Record<string, string> = {
  "Answer a message in the chat": "task.chatReply",
};

/** A task's title in the chosen language when the app wrote it; a person's title as written. */
export function taskTitle(title: string): string;
export function taskTitle(title: string | null | undefined): string | null | undefined;
export function taskTitle(title: string | null | undefined): string | null | undefined {
  if (!title) return title;
  const key = Object.hasOwn(TASK_TITLES, title) ? TASK_TITLES[title] : undefined;
  return key ? t(`backend.${key}`) : title;
}

// ---- activity events ----------------------------------------------------------------------------

function field(payload: unknown, key: string): string | null {
  if (typeof payload !== "object" || payload === null) return null;
  const v = (payload as Record<string, unknown>)[key];
  return typeof v === "string" && v !== "" ? v : null;
}

function number(payload: unknown, key: string): number | null {
  if (typeof payload !== "object" || payload === null) return null;
  const v = (payload as Record<string, unknown>)[key];
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

/** A status label from `lib.*Status.<status>.label`, or null when there is none. */
function statusLabel(ns: "taskStatus" | "agentStatus", status: string | null): string | null {
  if (!status) return null;
  const key = `lib.${ns}.${status}.label`;
  const label = t(key);
  return label === key ? null : label;
}

const NOTIFICATION_KINDS = new Set([
  "task_completed",
  "milestone_reached",
  "agent_blocked",
  "agent_failed",
  "approval_needed",
  "usage_limit_reached",
  "agent_switched_provider",
  "agent_resumed",
  "department_behind",
  "critical_issue",
  "system_notice",
]);

/**
 * An activity event's one-line summary in the chosen language, built from its kind and payload.
 * Events whose payload lacks what the sentence needs (older rows) keep their stored summary.
 */
export function eventText(event: Pick<AppEvent, "kind" | "summary" | "payload">): string {
  const p = event.payload;
  switch (event.kind) {
    case "notification_created": {
      const kind = field(p, "kind");
      if (kind && NOTIFICATION_KINDS.has(kind)) {
        return t(field(p, "severity") === "critical" ? "backend.event.notificationUrgent" : "backend.event.notification", { kind: t(`backend.notificationKind.${kind}`) });
      }
      break;
    }
    case "task_status_changed": {
      const title = field(p, "title");
      const from = statusLabel("taskStatus", field(p, "from"));
      const to = statusLabel("taskStatus", field(p, "to"));
      if (title && from && to) return t("backend.event.taskMoved", { title: taskTitle(title), from, to });
      break;
    }
    case "task_created": {
      const title = field(p, "title");
      if (title) return t("backend.event.taskCreated", { title: taskTitle(title) });
      break;
    }
    case "agent_status_changed": {
      const name = field(p, "name");
      const status = statusLabel("agentStatus", field(p, "status"));
      if (name && status) return t("backend.event.agentStatus", { name, status });
      break;
    }
    case "settings_changed": {
      const action = field(p, "action");
      if (action === "package_fetched") return t("backend.event.skillsFetched");
      if (action === "package_pending_review") return t("backend.event.skillsReview");
      if (action === "package_approved") return t("backend.event.skillsApproved");
      if (field(p, "key") || field(p, "subsystem")) return t("backend.event.settings");
      break;
    }
    case "messages_read": {
      const unread = number(p, "unread");
      if (unread !== null) return unread === 0 ? t("backend.event.read") : t("backend.event.unread", { n: unread });
      break;
    }
    case "message_updated":
      if (field(p, "employee_id")) return t("backend.event.chatChanged");
      break;
    case "message_posted":
      if (field(p, "employee_id")) return t("backend.event.chatPosted");
      break;
    case "employee_hired": {
      const title = field(p, "title");
      if (title) return t("backend.event.hired", { title });
      break;
    }
    case "company_created":
      if (field(p, "company_id")) return t("backend.event.companyCreated");
      break;
    case "catalog_models_added": {
      const models = (p as { models?: unknown } | null)?.models;
      if (Array.isArray(models)) return t("backend.event.modelsAdded", { n: models.length });
      break;
    }
    case "models_discovered": {
      const count = number(p, "count");
      if (count !== null) return t("backend.event.modelsFound", { n: count });
      break;
    }
    case "account_health_changed": {
      const status = field(p, "status");
      if (status) return t(status === "healthy" ? "backend.event.connectionWorks" : "backend.event.connectionProblem");
      break;
    }
    case "account_connected": {
      const provider = field(p, "provider");
      if (provider) return t(provider === "mock" ? "backend.event.practiceOn" : "backend.event.aiConnected");
      break;
    }
    case "task_assigned": {
      const title = field(p, "title");
      if (title) return t("backend.event.taskAssigned", { title: taskTitle(title) });
      break;
    }
    case "agent_started":
      if (field(p, "run_id")) return t("backend.event.workStarted");
      break;
    case "agent_completed":
      if (field(p, "employee_id")) return t("backend.event.workDone");
      break;
    case "model_request_completed": {
      const ok = (p as { success?: unknown } | null)?.success;
      if (typeof ok === "boolean") return t(ok ? "backend.event.aiAnswered" : "backend.event.aiFailed");
      break;
    }
    case "task_updated": {
      const change = field(p, "change");
      if (change === "work_ended") return t("backend.event.workEnded");
      if (change === "task_result_recorded") return t("backend.event.resultRecorded");
      break;
    }
    case "emergency_stop":
      return t("backend.event.stop");
    case "emergency_resume":
      return t("backend.stop.resumed");
  }
  return event.summary;
}
