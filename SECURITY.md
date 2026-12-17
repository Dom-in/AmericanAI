# Security Model

Security in AmericanAI is enforced by ordinary code outside any model. This
document states the rules the code upholds and where each is implemented.
Items marked **(planned)** are not yet built.

## Rules

| # | Rule | Where it is enforced |
|---|------|----------------------|
| 1 | Credentials are never stored in the database, config files or logs. | `aai-gateway::secrets` stores keys in Windows Credential Manager. The database holds an opaque reference. Tested in `tests/contract.rs`. |
| 2 | Agents never receive credentials. | Only provider adapters inside the gateway read secrets. The serialised account type has no secret field. |
| 3 | The UI cannot read a stored secret back. | Account commands accept a key and return only `has_secret`. |
| 4 | Model output cannot authorise actions. | `aai-core::policy` decides allow, require approval or deny from risk level and policy. |
| 5 | Critical actions always need a human. | `ApprovalPolicy::decide` returns `RequireApproval` for `Critical` under every policy. |
| 6 | The user can stop everything. | `AppCore::set_emergency_stop` persists a global stop that survives restarts. |
| 7 | Agents cannot grant themselves permissions. | Recruitment requires proposed tool permissions to be a subset of the requester's and the company's. |
| 8 | Sensitive actions leave an audit trail. | Every domain mutation publishes an event that is persisted to an append-only log. |
| 9 | Repository, web and marketplace content is untrusted input. | **(planned)** Tool results are passed as data, never as instructions; packages are scanned before use. |
| 10 | No unrestricted remote execution. | **(planned)** Bridge devices are paired, mutually authenticated and limited to declared capabilities. |

## Provider terms

AmericanAI uses only officially supported access: API keys, documented OAuth
flows and local endpoints. It does not extract session cookies, impersonate
first-party clients or work around subscription limits. A consumer
subscription (Claude.ai, ChatGPT) is not API access, and the app says so when
an account is added.

## Reporting

This project is private. Report issues directly to the repository owner.
