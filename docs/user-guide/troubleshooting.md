# Troubleshooting

Error boxes in the app have a **Copy details** button. It copies a short
reference (an error code and, for provider failures, its kind) and the message.
Include it when you report a problem. Detailed logs are in the data folder shown
on **Settings** (one file per day; the last 14 are kept).

## Messages from AI providers

These appear in chat, on runs and on **AI accounts**.

| Message | What to do |
|---|---|
| Rate limited | The provider is throttling this account. Wait and retry, or switch to another account or model. |
| Quota or credit exhausted | This account has no remaining quota or credit. Top it up with the provider, or switch to another account. |
| Authentication failed | The provider rejected the stored API key. Replace the key in AI accounts (Edit, then type the new key). |
| No API key stored | This account needs an API key. Add one in AI accounts. |
| Credential store unavailable | Windows Credential Manager could not be read. Check that you are signed in to Windows normally, then retry. |
| Model not found | The provider does not offer this model on this account. Choose **Discover models** on AI Models, or pick another model. |
| Conversation too long for this model | Switch to a model with a larger context, or start a new conversation. |
| Not supported by this model | Pick a different model. |
| Request rejected | The provider rejected the request as invalid. Retrying unchanged will not help. |
| Provider error | A server-side problem at the provider. Retry shortly, or switch account. |
| Network error | Check the connection; for a local server, check that it is running. |
| Timed out | Retry, or switch to another account or model. |
| Unexpected response | Retry; if it persists, the endpoint may not be compatible. |
| No usable account for this model | Every account that offers this model is cooling down, disabled or over its monthly limit. Wait for the cooldown, choose **Clear error and cooldown** on AI accounts, or pick another model. |
| Internal error | Something failed inside AmericanAI. The log file has the details. |

After fixing an account, choose **Clear error and cooldown**, then **Test**.

## Work that does not move

**A run says "Waiting for a model".** No usable account or model right now. It
continues by itself when one is usable. After fixing an account, open **More >
Who is working** and choose **Retry … waiting for a model**.

**A run says "Waiting for your approval".** Open **More > Approvals** and decide on
the request. See [Approvals and safety](approvals-and-safety.md).

**"Start work" is greyed out.** "Assign the task to an employee first."

**"…has no assignee; assign it before starting work".** Same cause: pick someone
under **Assigned to**.

**The task page says "The last attempt to work on this task failed".** Read the
message and code shown, fix the cause, choose **Dismiss**, then **Continue work**.

**A task stays in Reviewing.** Its acceptance criteria are waiting for you on
**Approvals**. **Mark verified and complete** is enabled only once every criterion is
ticked.

**Home lists "Interrupted when the app closed".** The run was mid-step when the app
stopped. AmericanAI picks interrupted runs up at the next start unless the
emergency stop is engaged.

**A board move snaps back.** The move was refused; the reason is shown above the
board.

## The emergency stop

**"emergency stop is engaged"**, "Automations are halted", or **Retry** is greyed
out with "Release the emergency stop first". Choose **Release** in the title bar
and confirm. Then choose **Continue work** on paused tasks.

## Planning

**"the company has no CEO to draft a plan; hire or reinstate one first".** Hire an
employee at the **Chief executive** level, or reinstate the suspended one.

**"The CEO could not draft a plan".** Open the plan to read the reason, then choose
**Try again**. Drafting needs a working AI account.

## Accounts and local models

**Local AI says "Not detected".** The server is not running or listens on another
port. Start it, or add it by hand on **AI accounts** with its Base URL.

**"No usable models." in the model picker.** Connect an account in **AI accounts**,
or choose **Discover models** in **AI Models**.

**Analytics shows unknown cost.** The model's price is not known. Enter it by
opening the model on **AI Models**.

## MCP servers

**"Approve for employees" is greyed out.** The server's trust is **Untrusted**, or
no enabled tool is usable. Set **Trust** to Standard or Trusted and enable tools.

**An employee cannot use an approved server.** Check that the company and the
employee both hold the grant, then restart AmericanAI.

**"Tool list changed: approval withdrawn".** The server changed its tools. Review
them and approve it for employees again.

## Security and backups

**"The security audit trail needs attention".** Open the security log and read the
**Integrity** panel. Keep a backup of your data before changing anything.

**Forgot the app passphrase.** On the lock screen, choose **Forgot the
passphrase?** and use your recovery code.

**"This backup cannot be restored".** The backup failed its check, or the
passphrase for an encrypted backup is wrong. Your data is unchanged.

**The app shows an error box at start and closes.** The data folder or database
could not be opened. The box gives the reason and the folder path.

**Something else is wrong.** Open **Settings > This app** and choose **Report a
problem**. It opens a public form on GitHub with only the version and Windows
filled in. You write the rest and send it yourself.
