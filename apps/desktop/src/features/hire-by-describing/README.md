# Describe the job

One sentence in, a job draft out, for the owner to change and accept.

- `HireByDescribing`: the whole path, mounted on the Employees page. Props: `companyId`, `org` (an `OrgView`), `onClose`, optional `initialDescription`. After the draft is saved as a job profile it opens the hire dialog (`features/hire-from-profile`) on it, where the owner picks the AI and confirms. Closing before the hire says that the job was kept and where to find it.
- `DescribeJobDialog`: only the describing and the draft, with its calls passed in as `api`. Use this when something else should happen with the saved profile (`onSaved`).
- From code: `draftJob({ description, company_id, model: null })` in `lib/api-jobs.ts` (command `job_draft`), or `aai_jobs::describe::draft_from_description` in Rust. Both work without a company and without any AI.

What holds, and where:

- A draft is text. It is not stored and gives no permission; saving and hiring are separate clicks, and the company's rules still withhold tools at the hire (`aai_jobs::hire_proposal`).
- Without a picked AI nothing is sent. The closest ready-made job is used, or a plain helper, and the screen says which.
- A picked AI is asked once, and only that one. Emergency stop, pauses, the connection and spending limits are checked in Rust first (`aai-app` jobs/describe.rs). If it cannot be used, the draft without AI is shown with the reason, and whether a request was sent.
