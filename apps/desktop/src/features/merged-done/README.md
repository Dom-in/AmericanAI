# Done waits for the merge

A task with a pull request is done only when GitHub says it was merged. The
rule is enforced in `aai-tasks` (`service/merge.rs`); these components only
show it. Each one loads its own data and renders nothing when there is nothing
to say.

| Component | Put it | Props |
|---|---|---|
| `MergeStatusCard` | on the task page | `taskId` |
| `MergeRuleSwitch` | on the project page (owner's switch) | `projectId` |
| `MergeWaitList` | above the review list | `companyId?` |
| `acceptedMessage(task, completed)` | in the review card's success toast, instead of always saying "completed" | |
