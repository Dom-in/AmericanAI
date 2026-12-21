# From "connect GitHub" to the first pull request

One checklist at `/repositories/guide`. It is offered by a link (`GuideLink`) on
GitHub's page in the Marketplace, on the Repositories page and on a task that
works without a repository. Nothing opens it by itself.

- **State.** `pull_request_guide` (`crates/aai-app/src/repos/guide.rs`) reads
  every step from the app and says which is the first missing one and why.
  Nothing is ticked or stored here, so a step undone later opens again. The page
  reads it again when something changes and when the window gets the focus.
- **Which repository.** `?repo=<id>` is one repository, `?repo=new` sets up
  another. Without it the backend picks the latest and the page puts it in the
  address, so the page does not jump to another one.
- **Doing.** Each step has one main button. It opens an existing screen or
  calls an existing command; there is no permission logic of its own here.
- **Permissions.** What an owner allows is a button of its own with its
  consequence above it. "Prepare it and let me open it" is preselected and
  counts only when saved.
- **Reading.** `<ol>` with `aria-current="step"`; done, next and later are also
  said in words. The heading of a step takes the focus when the step opens
  after an action, and the result is announced.

| File | What it holds |
|---|---|
| `PullRequestGuidePage.tsx` | Loads the state, the address, the choice of repository |
| `GuideView.tsx` | The list, the words, the end; holds the GitHub dialog so that it survives a refresh |
| `StepBody.tsx`, `EmployeeStep.tsx`, `TaskStep.tsx` | What each open step says and does |
| `Step.tsx`, `useAct.tsx`, `logic.ts` | Shared parts: reason and button, running an action with its error, pure logic |
