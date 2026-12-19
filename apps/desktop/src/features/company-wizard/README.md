# New company wizard

A step-by-step "New company" flow built around the owner's plan: connect
agents in the Agents tab, pick a boss (CEO) and the boss's fallback agents
from them, then let the boss staff the company within the app's rules.

1. **Basics**: name, mission, template or blank. Picking a template fills an empty name and mission (typed text is kept).
2. **Choose the boss**: one card per connected model (connection kind: API key / Signed in / Local; provider, connection name, tier badge, status). Only `ready` agents can be chosen: cards that need a sign-in, have reached their limit, are unavailable or turned off are greyed out with their status as the reason (checked before the backend's verdict), and cards the backend rates as too weak for a CEO are greyed out with its reason. Nothing connected: an empty state with "Open the Agents tab" (`onOpenAgents`) and "Check again".
3. **Boss's fallback agents**: the shared `FallbackChainEditor` (features/fallback-blocks), seeded with the boss on its own connection followed by "Ask me". "Auto set up" calls the adapter's `proposeChain`. Every edit is kept in the draft as it is made (`onChange`); "Apply to whole company" is hidden (`hideApplyToCompany`).
4. **How the boss runs the team**: "Boss sets up models and fallbacks": Ask me (default) / Automatically, within the rules / I'll do it myself, each explained, plus the rules the app enforces whatever is chosen.
5. **Review and create**: a summary with a Change button per row, then Create company.

Mounted at `/companies/new` (`NewCompanyPage.tsx`, the "New company with a
boss" button on the Companies page) with `companyWizardApi` from
`lib/api-staffing.ts`. The wizard itself never calls Tauri: everything goes
through the `CompanyWizardApi` prop, and only loading and error states are
shown until the adapter answers.

## Files

| File | What it holds |
|---|---|
| `types.ts` | `ConnectedPoolItem`, `ConnectedPool`, `BossChoice`, `BossStaffingMode`, `CreateCompanyRequest`, `WizardTemplate`, `CompanyWizardApi`; chain and eligibility types re-exported from fallback-blocks |
| `logic.ts` | Pure logic: steps, basics validation, template fill, eligibility probe chain, boss candidates, boss chain seed, step problems, reachable steps, create request, summary, mode texts |
| `bossChainApi.ts` | Adapts `CompanyWizardApi` to the editor's `FallbackChainApi` for the not-yet-created boss (`DRAFT_BOSS_ID` = the nil UUID `00000000-0000-0000-0000-000000000000`); saving keeps the chain in the wizard |
| `CompanyWizard.tsx` | `CompanyWizard` (loads through the adapter) and `WizardBody` (the wizard once loads are under way; exported for tests) |
| `company-wizard.css` | Styles, tokens only; imported by the wizard. Tier badges use `.fb-tier` from fallback-blocks |
| `logic.test.ts`, `CompanyWizard.test.ts`, `fixtures.test-data.ts` | Unit and static-render tests; fixtures are never imported by the wizard |

## Keyboard and focus

Every choice is a native radio group (arrow keys move within a group, Tab
leaves it). Enter in the name field moves on, like Next. Moving between
steps puts focus on the new step's heading, so a screen reader announces it.
The step list at the top opens any step up to the furthest one that is
reachable; later steps are disabled with "(not available yet)". Next and
Create stay disabled while the step has a problem, and the reason is shown
beside them (`aria-describedby`). Inside step 3 the editor's own keys apply
(see fallback-blocks/README.md).

## How the boss's eligibility is checked

`CompanyWizardApi.checkEligibility(position, chain)` is the staffing crate's
`eligibility_report` for a draft subject in `position` (no employee exists yet).
The wizard uses it twice:

- to rate the pool for the CEO seat: one chain with a Try step per pool item, **step id = pool item id** (`poolProbeChain`), ending with an "Ask me" step whose id is `__wizard_probe_end__`;
- inside the chain editor, for the boss's real chain.

The backend decides; the wizard only shows the verdicts. A pool item the
report does not mention is not selectable.

## Wiring steps

1. **Types.** `ConnectionKind` (`api_key | subscription | local`), `PoolStatus` (`ready | needs_sign_in | limit_reached | unavailable | disabled`) and `BossStaffingMode` (`ask_me | auto_within_rules | off`, the crate's `BossSetupMode`) use the `aai-staffing` serde strings. `ConnectedPoolItem` is a flattened `PoolEntry`; flatten it in the adapter. `BossChoice` (which pool model is the boss) is the wizard's own type, not the crate's `BossAssignment` (a boss's proposal for one hire).
2. **Backend commands** (Rust, `apps/desktop/src-tauri/src/commands/`, registered in `lib.rs`, a line in `commands.list` and `allow-...` in `capabilities/default.json`, as for every command). Suggested names:
   - `company_templates` already exists (`api.companyTemplates()` → `TemplateSummary[]`); map it to `WizardTemplate` (`mission` from the template, or `null`). No new command needed.
   - `staffing_connected_pool` → `ConnectedPool`: every (connection, model) the owner connected in the Agents tab, with connection kind, staffing tier and status.
   - `staffing_check_draft_eligibility { position, chain }` → `EligibilityReport` for a draft subject (no employee id yet; tools in use for a CEO).
   - `staffing_propose_draft_chain { position, boss }` → `ChainProposal` from connected models only, starting with the boss.
   - `company_create_with_boss { request: CreateCompanyRequest }` → `CreatedCompany`: in one transaction create the company (from the template or blank), hire the CEO on `boss`, save `boss_chain` for the CEO (replace the nil-UUID `employee_id` with the new CEO id and validate it again), store `boss_staffing_mode`, and append the owner action to the audit log.
3. **Adapter.** In a new `lib/api-company-wizard.ts`, export one module-level `companyWizardApi: CompanyWizardApi` built from typed `call<T>(command, args)` wrappers (the pattern of the other `api-*.ts` files). Keep its identity stable: the wizard reloads when `api` changes.
4. **Mount.** For example as a route `/companies/new` in `app/routes.tsx`:
   ```tsx
   <Page title="New company">
     <CompanyWizard
       api={companyWizardApi}
       onOpenAgents={() => navigate("/agents")}
       onCreated={(c) => { void queryClient.invalidateQueries({ queryKey: queryKeys.companies }); navigate(`/companies/${c.company_id}`); }}
       onCancel={() => navigate("/companies")}
     />
   </Page>
   ```
   Then point the Companies page's "New company" button at that route (or replace its dialog), and add a command-palette action if routes are not registered there automatically.
5. **Invalidate** companies, employees and anything showing the CEO's chain after `onCreated`.

## Notes on step 3

- The editor is mounted with `onChange`, so every edit (add, move, remove, change, undo, redo, accepted proposal) goes straight into the draft; there is nothing to save in this step. The editor's own Save button still works and does the same.
- It is mounted with `hideApplyToCompany`: the company does not exist yet, so there is no company-wide apply.
