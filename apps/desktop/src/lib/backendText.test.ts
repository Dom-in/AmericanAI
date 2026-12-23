import { afterEach, describe, expect, it } from "vitest";
import { backendLine, backendText, eventText, taskTitle } from "./backendText";
import { integrityProblems } from "./audit";
import type { AuditIntegrity } from "./api-audit";
import { LOCALES, loadLocale, messagesOf, setLocale, t } from "@/lib/i18n";

afterEach(() => setLocale("en"));

const EXHAUSTED = 'all options exhausted: mock-fast on "Practice": account disabled; mock-smart on "Practice": account disabled';

describe("a task's work folder", () => {
  // The sentences of aai-app dev_workspaces and aai-git worktree.rs, as they arrive.
  it.each([
    ["an employee is working on this task; stop the work first", "folder.working"],
    ['conflict: "Preview" is still running in this repository; stop it first', "folder.actionRuns"],
    ["something is running in this folder; stop it first", "folder.running"],
    ["conflict: the emergency stop is on; nothing is deleted until you release it", "folder.stopped"],
    ["conflict: the folder changed since you looked at it, so nothing was deleted; look at it again", "folder.changed"],
    ["conflict: this folder holds commits that are on no branch (0123456789); put them on a branch first", "folder.looseCommits"],
    ["conflict: the workspace's folder is no longer on this computer", "folder.gone"],
    ["conflict: D:\\w\\a was replaced by a link to another place, so the app does not touch it", "folder.link"],
    ["conflict: a program still uses this folder, so nothing was deleted (x); close it and clean up again", "folder.inUse"],
    ["conflict: some files of the folder could not be deleted (x); clean up again", "folder.leftOver"],
  ])("knows %s", (text, key) => {
    expect(backendText(text).key).toBe(key);
  });

  it("names the loose commit", () => {
    expect(backendLine("this folder holds commits that are on no branch (0123456789); put them on a branch first")).toContain("0123456789");
  });
});

describe("backend text", () => {
  // As aai-runtime, aai-security, aai-org, aai-workforce and aai-extagent write them.
  it.each([
    ["waiting for a person to approve `fs_write` (approval 01a299c5-2389-758c-85bd-fcf63a152d63)", "wait.approve"],
    ["no standing or run permission covers this exact action", "perm.none"],
    ["the owner has not allowed this employee to change files", "perm.files"],
    ["claude-code finished; its changes await review", "wait.outsideWork"],
    ["claude-code on this computer is too old to keep its changes inside the work folder (version: 1.2.3)", "start.appTooOld"],
    ["this work was delegated by employee 01a299c5, who has no permission for this action; delegated work never gets more autonomy than whoever asked", "perm.asker"],
    ["delete actions at critical risk need a person's approval every time; they can never be allowed permanently", "perm.always"],
    ["the approval rule of the job this employee was hired for counts again", "jobRules.again"],
    ["Updated details of Elena (Editor)", "audit.details"],
    ["invalid input: path refused: D:\\old\\w: outside the company's worktree folder D:\\new\\w", "folder.outside"],
    ["the hiring limit for this goal was reached", "autopilot.limit"],
    ["no job profile fits this skill", "autopilot.noProfile"],
    ['no connected model can run "Technical Writer"', "autopilot.noModel"],
    ['no rated model is good enough for "Technical Writer"; rate a model, or hire it yourself on an unrated one', "autopilot.unrated"],
    ['"Reverse Engineer" needs you to state a purpose and confirm your rights; hire it yourself', "autopilot.needsPurpose"],
    ["the job profiles could not be read: storage error: locked", "autopilot.profilesUnreadable"],
  ])("knows %s", async (text, key) => {
    await setLocale("pl");
    const shown = backendText(text);
    expect(shown.key).toBe(key);
    expect(shown.text).not.toMatch(/approv|permission|employee|folder D:/);
  });

  it("says why work did not go on, and keeps the English behind it", async () => {
    await setLocale("pl");
    const raw = "Work did not continue: invalid input: path refused: D:\\old\\w: outside the company's worktree folder D:\\new\\w";
    const shown = backendText(raw);
    expect(shown.text).toBe("Praca nie ruszyła dalej: Pliki tego zadania są poza folderem tej firmy, więc aplikacja ich nie rusza.");
    expect(shown.detail).toBe(raw);
    expect(backendLine("Work did not continue: something new")).toBe("Praca nie ruszyła dalej: something new");
  });

  it("says why a linked PC did not do a task", () => {
    expect(backendLine('Returned from paired device "DESKTOP": it declined the task (its owner said no)')).toBe("Came back from DESKTOP: its owner said no");
    expect(backendLine('Returned from paired device "DESKTOP": it stopped answering (disconnected or too slow)')).toBe("Came back from DESKTOP: it stopped answering");
    expect(backendLine('The work failed on paired device "DESKTOP": something new')).toBe("It did not work on DESKTOP: something new");
    expect(backendLine("the time allowed without asking is over")).toBe("the time without asking ended there");
  });

  // As aai-runtime engine/lost.rs writes it, alone on a run and after "Waiting for an available model: " on its task.
  it("says which model failed and why when no other can take over", async () => {
    const lost = (what: string) =>
      `qwen3.5:4b on "Ollama (Ollama)" ${what} and no other model can take it over. Choose a model that can use tools, or add another model. Last error: not supported by this provider: x`;
    for (const [what, key] of [
      ["cannot use tools, which this work needs,", "lostNoTools"],
      ["wrote tool calls that could not be read, also when asked again,", "lostBadToolCalls"],
      ["did not answer, also when tried again,", "lostNoAnswer"],
      ["could not do this work,", "lostFailed"],
    ] as const) {
      const raw = lost(what);
      expect(backendText(raw)).toEqual({ text: t(`backend.run.${key}`, { model: "qwen3.5:4b", provider: "Ollama (Ollama)" }), detail: raw, key: `run.${key}` });
    }
    await setLocale("de");
    const raw = lost("cannot use tools, which this work needs,");
    const waiting = backendText(`Waiting for an available model: ${raw}`, "task");
    expect(waiting.key).toBe("wait.modelBecause");
    expect(waiting.text).toContain("qwen3.5:4b auf Ollama (Ollama) kann keine Werkzeuge nutzen");
    expect(waiting.text).not.toContain("Last error");
  });

  it("translates the router's 'all options exhausted' and keeps the English as detail", async () => {
    await setLocale("pl");
    const shown = backendText(EXHAUSTED);
    expect(shown.key).toBe("router.exhausted");
    expect(shown.text).toMatch(/^Żaden model AI/);
    expect(shown.text).not.toMatch(/exhausted|mock-fast/);
    expect(shown.detail).toBe(EXHAUSTED);
  });

  it("reads the error prefix and the waiting-for-a-model wrapper", async () => {
    await setLocale("pl");
    expect(backendText(`provider error: ${EXHAUSTED}`).key).toBe("router.exhausted");
    const waiting = backendText(`Waiting for an available model: ${EXHAUSTED}`);
    expect(waiting.text).toMatch(/^Czeka na wolny model AI\. Żaden model AI/);
    expect(waiting.detail).toContain("mock-fast");
    expect(backendLine("Waiting for an available model: ")).toBe("Czeka na wolny model AI.");
    expect(backendText("no eligible option, waiting for the owner: x on \"y\": too slow").key).toBe("router.notAllowed");
    expect(backendText("all options exhausted: no models are registered (connect an account and discover its models)").key).toBe("router.noModels");
  });

  it("says why a boss in a coding app could not plan", async () => {
    const limit = "provider error: planner model failed: provider error: Claude Code reached its limit until 14:00";
    expect(backendText(limit)).toMatchObject({ key: "bossApp.limitUntil", text: "Claude Code reached its limit until 14:00" });
    expect(backendText("Claude Code is not signed in").key).toBe("bossApp.signedOut");
    expect(backendText("invalid input: Freebuff only opens in a terminal you drive, so it cannot plan or answer by itself; it cannot be the boss").key).toBe("bossApp.terminalOnly");
    await setLocale("de");
    expect(backendLine(limit)).toBe("Claude Code hat sein Limit bis 14:00 erreicht");
  });

  it("translates what the bell says about models, accounts and automations", async () => {
    await setLocale("pl");
    const lines: [string, string][] = [
      ["Ola switching model: provider unavailable", "Ola potrzebuje innego modelu AI"],
      ["Ola resumed work: Raport", "Ola wraca do pracy: Raport"],
      ["Account unavailable", "Konto AI nie działa"],
      ['account "atrapa" is now unavailable', "Konta „atrapa” nie można teraz używać."],
      ["Usage limit reached: Praca", "Konto AI osiągnęło limit: Praca"],
      ["Automation needs your answer: Faktury", "Automatyzacja czeka na twoją odpowiedź: Faktury"],
      ["Ola was interrupted; progress saved", "Ola: praca przerwana, postęp zapisany"],
      ['authentication failed: {"error":{"message":"Incorrect API key"}}', "Usługa AI odrzuciła klucz."],
      ["rate limited (retry after 120s)", "Usługa AI prosi, aby poczekać: za dużo żądań."],
      ["network error: local server is not running", "Nie udało się połączyć z usługą AI."],
    ];
    for (const [raw, shown] of lines) expect(backendLine(raw)).toBe(shown);
  });

  it("says which account blocks the work and what the owner can do", async () => {
    await setLocale("pl");
    const key = backendText('Waiting for an available model: all options exhausted: a on "Lokalny": account disabled; b on "Praca": account paused after rejected credentials: needs the owner\'s attention');
    expect(key.text).toContain("Klucz konta „Praca” został odrzucony");
    expect(key.text).toContain("Konta AI");
    const local = new Date();
    local.setUTCHours(22, 51, 0, 0);
    const time = `${String(local.getHours()).padStart(2, "0")}:${String(local.getMinutes()).padStart(2, "0")}`;
    for (const why of ["in cooldown until 22:51 UTC", "paused after credits or usage limit until 22:51 UTC"]) {
      const rest = backendText(`Waiting for an available model: all options exhausted: b on "Praca": account ${why}`);
      expect(rest.text).toContain(`„Praca” po błędzie odpoczywa do ${time}`);
    }
  });

  it("says why a task waits for another one, and when the owner has to start it", async () => {
    await setLocale("pl");
    expect(backendLine('Waits for "Fix the pool": both change src/db.rs. It starts when that work ends.')).toMatch(/„Fix the pool”.*ruszy samo/);
    expect(backendLine('Waited for "Fix the pool", which has ended, but cannot start yet: conflict: busy. It is tried again by itself.')).toContain("spróbuje ponownie");
    expect(backendLine("Waited for another task when everything was stopped. It does not start by itself any more: start it when you are ready.")).toContain("Rozpocznij pracę");
  });

  it("translates fixed reasons and stop sources, with parameters", async () => {
    await setLocale("pl");
    expect(backendLine("Waiting for a person to approve `write_file`")).toBe("Czeka, aż zatwierdzisz write_file.");
    expect(backendLine("engaged from the desktop app")).toBe("Włączone w aplikacji");
    const late = backendText("engaged from the tray menu; recorded late, engaged at 2026-12-20T10:00:00Z");
    expect(late.text).toBe("Włączone z menu w zasobniku");
    expect(late.detail).toContain("recorded late");
    expect(backendLine("Emergency stop activated")).toBe("Zatrzymanie awaryjne jest włączone");
    expect(backendLine("Emergency stop engaged: all agent activity halted")).toBe("Cała praca pracowników została zatrzymana.");
  });

  it("translates why a task waits after its work is finished, and a pause with no reason", async () => {
    await setLocale("pl");
    expect(backendText("Paused: ")).toEqual({ text: "Wstrzymane.", detail: null, key: "wait.paused" });
    expect(backendText("Paused: the owner paused the company").detail).toBe("Paused: the owner paused the company");
    expect(backendText("Work finished; awaiting verification of acceptance criteria")).toEqual({
      text: "Praca jest skończona i czeka na sprawdzenie według kryteriów akceptacji.",
      detail: null,
      key: "wait.verify",
    });
    const pr = "Work finished, but pull request #12 was closed without merging";
    expect(backendText(pr)).toEqual({ text: "Praca jest skończona, ale potrzebuje twojej decyzji.", detail: pr, key: "wait.finishedBut" });
  });

  it("leaves text it does not know as it is", async () => {
    await setLocale("pl");
    expect(backendText("Rate limit hit on the vendor side")).toEqual({ text: "Rate limit hit on the vendor side", detail: null, key: null });
    expect(backendText(null).text).toBe("");
  });

  it("translates titles of tasks the app made, not a person's titles", async () => {
    await setLocale("pl");
    expect(taskTitle("Answer a message in the chat")).toBe("Odpowiedz na wiadomość na czacie");
    expect(taskTitle("Fix the login page")).toBe("Fix the login page");
    expect(taskTitle(null)).toBeNull();
  });
});

describe("notifications in the bell", () => {
  it("says the backend's titles and lines in the owner's language", async () => {
    await setLocale("pl");
    expect(backendLine("Task completed")).toBe("Zadanie ukończone");
    expect(backendLine("Task completed: Answer a message in the chat")).toBe("Zadanie ukończone: Odpowiedz na wiadomość na czacie");
    expect(backendLine("Approval needed: Alex")).toBe("Potrzebna zgoda: Alex");
    expect(backendText('provider overloaded or server error (500): {"error":"x"}')).toMatchObject({ text: expect.stringContaining("ma awarię"), detail: expect.stringContaining("500") });
    expect(backendLine("the AI answered with nothing, also when asked again")).toMatch(/pustą wiadomością/);
    expect(backendLine("Emergency stop released")).toBe("Wyłączono zatrzymanie awaryjne");
    expect(backendLine("permission denied: everything was stopped, so the request to the model was ended")).toContain("Włączono zatrzymanie awaryjne");
    expect(backendText("Alex completed: Napisz odpowiedź\n\nThe owner is talking with you")).toMatchObject({ text: "Alex ma gotowe: Napisz odpowiedź", key: "notify.finished" });
  });

  it("leaves other text as it is", async () => {
    await setLocale("pl");
    expect(backendLine("Task completed early, see notes")).toBe("Task completed early, see notes");
    expect(backendLine("Agent failedover")).toBe("Agent failedover");
  });
});

describe("activity lines", () => {
  it("builds the line from kind and payload", async () => {
    await setLocale("pl");
    expect(eventText({ kind: "notification_created", summary: "Notification recorded (critical_issue, critical)", payload: { kind: "critical_issue", severity: "critical" } })).toBe(
      "Pilne powiadomienie: poważny problem",
    );
    expect(
      eventText({ kind: "task_status_changed", summary: "Task \"x\" moved from in_progress to waiting", payload: { title: "Answer a message in the chat", from: "in_progress", to: "waiting" } }),
    ).toBe("Zadanie „Odpowiedz na wiadomość na czacie”: W toku → Oczekuje");
    expect(eventText({ kind: "agent_status_changed", summary: "Alex is now waiting for resources", payload: { name: "Alex", status: "waiting_for_resources" } })).toBe("Alex: Czeka na model");
    expect(eventText({ kind: "emergency_stop", summary: "Emergency stop engaged: all agent activity halted", payload: null })).toMatch(/^Włączono zatrzymanie awaryjne/);
  });

  it("says what a newcomer's first minutes did in their language, without our internal words", async () => {
    await setLocale("pl");
    const line = (kind: string, payload: unknown) => eventText({ kind, summary: "English summary", payload });
    const lines = [
      line("settings_changed", { key: "preferences" }),
      line("settings_changed", { action: "package_fetched", package_id: "americanai.starter-skills" }),
      line("settings_changed", { action: "package_pending_review", findings: 0 }),
      line("settings_changed", { action: "package_approved", approved_by: "americanai (built-in, first-party)" }),
      line("messages_read", { employee_id: "e", unread: 0 }),
      line("messages_read", { employee_id: "e", unread: 2 }),
      line("message_updated", { employee_id: "e", change: "delivery" }),
      line("message_posted", { employee_id: "e" }),
      line("employee_hired", { employee_id: "e", title: "Obsługa klienta" }),
      line("company_created", { company_id: "c" }),
      line("catalog_models_added", { models: ["mock-fast", "mock-smart"] }),
      line("models_discovered", { account_id: "a", count: 2 }),
      line("account_health_changed", { account_id: "a", status: "healthy" }),
      line("account_health_changed", { account_id: "a", status: "cooling_down" }),
      line("account_connected", { account_id: "a", provider: "mock" }),
      line("account_connected", { account_id: "a", provider: "open_ai" }),
      line("task_assigned", { title: "Answer a message in the chat" }),
      line("agent_started", { run_id: "r" }),
      line("agent_completed", { employee_id: "e" }),
      line("model_request_completed", { success: true }),
      line("model_request_completed", { success: false }),
      line("task_updated", { change: "work_ended" }),
      line("task_updated", { change: "task_result_recorded" }),
    ];
    expect(lines).not.toContain("English summary");
    expect(lines[5]).toBe("Nieprzeczytane wiadomości: 2");
    expect(lines[8]).toBe("Zatrudniono jako: Obsługa klienta");
    expect(lines[14]).toBe("Połączono tryb próbny");
    expect(lines[16]).toBe("Przydzielono zadanie „Odpowiedz na wiadomość na czacie”");
    for (const l of lines) expect(l).not.toMatch(/mock|provider|dostawc/i);
    expect(line("task_updated", { change: "something_else" }), "a change it has no words for").toBe("English summary");
  });

  it("keeps the stored summary of older rows that lack the details", async () => {
    await setLocale("pl");
    const old = { kind: "task_status_changed", summary: "Task \"x\" moved from in_progress to waiting", payload: { from: "in_progress", to: "waiting" } };
    expect(eventText(old)).toBe(old.summary);
    expect(eventText({ kind: "account_connected", summary: "Account connected", payload: {} })).toBe("Account connected");
  });
});

describe("audit trail problems", () => {
  const base: AuditIntegrity = {
    checked_at: "2026-12-20T10:00:00Z",
    report: { ok: false, entries_checked: 3, segments_checked: 0, head_seq: 3, first_break: { seq: 1, kind: "hash_mismatch", detail: "row hash does not match its content" }, anchor: "current", tamper_alerts: 2, recording_gaps: 0, lost_entries: 0 },
    error: null,
    problems: ["The audit trail is damaged at entry 1: row hash does not match its content", "The trail records 2 earlier tampering alert(s)."],
  };

  it("says each problem in the chosen language, the English detail apart", async () => {
    await setLocale("pl");
    const problems = integrityProblems(base);
    expect(problems.map((p) => p.text)).toEqual(["Wpis 1 jest uszkodzony.", "Dziennik zawiera 2 wcześniejsze ślady ingerencji."]);
    expect(problems[0]?.detail).toBe("row hash does not match its content");
  });

  it("keeps the explanation that a restore removed the newest entries, translated", async () => {
    await setLocale("pl");
    const restored: AuditIntegrity = {
      ...base,
      report: { ...base.report!, first_break: { seq: 40, kind: "truncated", detail: "the anchor points past the end" }, tamper_alerts: 0 },
      problems: ["The audit trail is damaged at entry 40: the anchor points past the end", "A backup made 2026-12-19 08:00 UTC was restored at this start. Audit entries recorded after that backup are not in the restored data, which is what this finding reports."],
      restored_backup_made_at: "2026-12-19T08:00:00Z",
    };
    const texts = integrityProblems(restored).map((p) => p.text);
    expect(texts).toHaveLength(2);
    expect(texts[0]).toBe("Wpis 40 jest uszkodzony.");
    expect(texts[1]).toMatch(/^Przy starcie aplikacji przywrócono kopię zapasową z .*2026/);
    expect(texts.join(" ")).not.toMatch(/backup|restored/);
    // Without a restore, no such sentence.
    expect(integrityProblems({ ...restored, restored_backup_made_at: null }).map((p) => p.text)).toEqual(["Wpis 40 jest uszkodzony."]);
  });

  it("says entries are missing without a count when none are counted as lost", async () => {
    await setLocale("pl");
    const gaps: AuditIntegrity = { ...base, report: { ...base.report!, ok: true, first_break: null, tamper_alerts: 0, recording_gaps: 1, lost_entries: 0 }, problems: ["0 entries could not be written to the trail (1 recorded gap); it is incomplete there."] };
    const texts = integrityProblems(gaps).map((p) => p.text);
    expect(texts).toEqual(["Niektórych wpisów nie udało się zapisać w dzienniku, więc jest w tym miejscu niepełny."]);
    expect(texts[0]).not.toMatch(/\b0\b/);
    const counted = integrityProblems({ ...gaps, report: { ...gaps.report!, lost_entries: 3 } }).map((p) => p.text);
    expect(counted).toEqual(["3 wpisów nie udało się zapisać w dzienniku, więc jest w tym miejscu niepełny."]);
  });

  it("is empty when the trail is intact, and keeps stored words without a report", () => {
    expect(integrityProblems({ ...base, problems: [] })).toEqual([]);
    expect(integrityProblems({ ...base, report: null, problems: ["x"] })).toEqual([{ text: "x", detail: null }]);
  });
});

describe("the notice about planted orders", () => {
  it("is in plain words and keeps the name", () => {
    expect(backendText("A text tried to give orders").key).toBe("orders.title");
    const body = backendText("Ada read something that tries to give AI employees orders (read file NOTES.md). Ada was told not to follow it.");
    expect(body.key).toBe("orders.body");
    expect(body.text).toContain("Ada read a text");
  });
});

describe("backend messages", () => {
  it("has every key in every language", async () => {
    await Promise.all(LOCALES.map((l) => loadLocale(l.code)));
    const english = [...messagesOf("en").keys()].filter((k) => k.startsWith("backend."));
    expect(english.length).toBeGreaterThan(30);
    for (const { code } of LOCALES) {
      const keys = new Set([...messagesOf(code).keys()].filter((k) => k.startsWith("backend.")));
      expect(english.filter((k) => !keys.has(k)), code).toEqual([]);
    }
  });
});

describe("why a backup could not be copied or read", () => {
  it("says what is wrong with the path", () => {
    expect(backendText("invalid input: D:\\none is not an existing folder").key).toBe("backup.noFolder");
    expect(backendText("conflict: D:\\x\\a.aaibak already exists; nothing was overwritten").key).toBe("backup.exists");
    expect(backendText("invalid input: D:\\x\\a.aaibak is not a backup file").key).toBe("backup.notFound");
  });
});

describe("why a plan could not be drafted", () => {
  afterEach(() => setLocale("en"));
  it("is translated through every prefix, with the AI's own words kept as the detail", async () => {
    await setLocale("pl");
    expect(backendLine("planner model failed: provider error: no model can serve this request: no models are registered (connect an account and discover its models)")).toContain("Nie ma jeszcze żadnych modeli AI");
    const bad = "the model produced no valid output in 3 attempt(s); errors of the last attempt: missing field `tasks`";
    expect(backendText(bad)).toMatchObject({ key: "plan.noValidOutput", detail: bad });
  });

  it("names the owner's own rules as the reason, not a fault, and says what to change", () => {
    const none = (list: string) => backendText(`planner model failed: provider error: no model can serve this request: ${list}`);
    const rules = none("2 models excluded: not in the employee's fallback chain; 1 excluded: a ChatGPT plan and an OpenAI API key never replace each other by themselves; choose this account to use it; 1 excluded: estimated cost above the $0.5 per-request cap; 1 excluded: account disabled");
    expect(rules.key).toBe("router.noFit");
    expect(rules.text).toBe([t("backend.router.noFit"), t("backend.router.why.chain"), t("backend.router.why.choose"), t("backend.router.why.cost")].join(" "));
    expect(rules.text).not.toMatch(/failed|over its limit/);
    expect(rules.detail).toContain("account disabled");
    const why = (reason: string) => none(`1 model excluded: ${reason}`).text.replace(`${t("backend.router.noFit")} `, "");
    for (const [reason, key] of [
      ["account excluded by preferences", "off"],
      ["provider OpenAI excluded by preferences", "off"],
      ["account reached its $20 monthly spend limit", "limit"],
      ["account in cooldown until 14:32 UTC", "paused"],
      ["account paused after rate limit until 14:32 UTC", "paused"],
      ["account paused after sign-in failure: needs the owner's attention", "attention"],
      ["not eligible for this employee: too weak; too slow", "notAllowed"],
      ["pricing unknown (known pricing required)", "cost"],
      ["no vision support", "ability"],
      ["context window too small (about 9000 tokens needed)", "size"],
      ["already failed for this work", "failed"],
      ["model no longer offered by its account", "gone"],
      ["not a local model (local only requested)", "rule"],
    ] as const)
      expect(why(reason), reason).toBe(t(`backend.router.why.${key}`));
    // A reason this version does not know: nothing is guessed, the English stays behind Details.
    expect(none("1 model excluded: something new")).toMatchObject({ text: t("backend.router.noFit"), key: "router.noFit" });
  });
});

describe("a list of permissions that has changed", () => {
  it("is said in the app's language, as the backend writes it", () => {
    const said = backendText("conflict: what comes into effect with this has changed; look at the list again");
    expect(said).toEqual({ text: t("backend.perm.listChanged"), detail: null, key: "perm.listChanged" });
    expect(said.text).toContain("Nothing was changed");
  });
});

describe("a backup at an agent app's limit", () => {
  // The sentences of aai-app ext_agents/handover.rs and backup.rs, as they arrive.
  it.each([
    ["Codex carries on until Claude Code's limit resets (it resets at 2026-12-22T14:00:00+00:00)", "limit.handover"],
    ["Main / m carries on until Claude Code's limit resets (the vendor did not say when it resets)", "limit.handoverUnknown"],
    ["Claude Code's limit has reset: it carries on with the work Codex did", "limit.back"],
    ["invalid input: Claude Code: Work cannot be a backup for Claude Code: same_vendor", "limit.refused"],
    ["invalid input: Work agent cannot be a backup for Claude Code: unknown_vendor", "limit.refused"],
    ["invalid input: Antigravity two cannot be a backup for Claude Code: two_of_one_vendor", "limit.refused"],
  ])("knows %s", (text, key) => {
    expect(backendText(text).key).toBe(key);
  });

  it("says who works now and why a backup was refused, in the owner's words", () => {
    expect(backendLine("Codex carries on until Claude Code's limit resets (the vendor did not say when it resets)")).toBe("Codex carries on until Claude Code's limit resets; Claude Code did not say when");
    expect(backendLine("Claude Code: Work cannot be a backup for Claude Code: same_vendor")).toContain("get around Claude Code's limit");
  });
});
