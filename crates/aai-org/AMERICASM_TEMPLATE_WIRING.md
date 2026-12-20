# AmericasM dev team template: wiring

Status (v0.1.1): wired in `aai-app/src/repos/template.rs`, except the check
plan (point 1, second bullet: aai-projectkit is another area).
`company_create_from_template` calls `AppCore::apply_template_extras` (skills
for the named roles, repository defaults for a matching connected
repository), and `git_connect_repository` clones `dev` and applies the
defaults (`selected_for_agents`, work branch `dev`, new branch per change,
pattern `ai/{employee}/{task-slug}`) when the repository is `Vonsek/AmericasM`.

The template `americasm_dev` (`src/templates/americasm_dev.rs`) is registered in
`templates::all()`, so `create_company_from_template("americasm_dev", ..)`, the
`company_templates` command and the company wizard pick it up with no further
changes. Two parts are data only and still need a caller to apply them:

1. **Repository defaults.** `aai_org::templates::repo_defaults("americasm_dev")`
   returns `RepoDefaults` (repository `Vonsek/AmericasM`, work branch `dev`,
   new branch per change with pattern `ai/{employee}/{task-slug}`, PRs into
   `dev`, commit style, check plan, CI notes). After a company is created from
   this template and the repository is connected, the desktop command layer
   should:
   - call `aai-reposync` with a `SettingsPatch { work_branch: Some(Some("dev")),
     allow_new_branches: Some(true), branch_pattern: Some(pattern), .. }`;
   - set the owner check plan in `aai-projectkit` from `checks` (one
     `CheckStep` per entry, in order), or compare it with the detected plan
     and show any difference.
   `aai-org` does not depend on those crates, so this belongs in
   `apps/desktop/src-tauri/src/commands/companies.rs`.

2. **Skill assignments.** `RepoDefaults::skill_assignments` lists
   `(role title, skill id)` pairs: the Lua & Resource Scripter and the
   Researcher get the built-in `aai-skills` skill `americasm-expert`. After
   instantiation, map each title to the created employee and call
   `SkillService::assign(&SkillRef { package_id: BUILTIN_PACKAGE_ID.into(), name: "americasm-expert".into() }, &Scope::Employee(id.to_string()), true)`
   (`BUILTIN_PACKAGE_ID` = `americanai.starter-skills`; the package must be
   approved first, or `assign` refuses).
   The org-level `Skill` entries named "AmericasM Expert" are competency labels
   only; they do not enable the skill.
