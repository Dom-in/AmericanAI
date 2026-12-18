# Handover note template

Copy this structure. Keep every heading; write "None" where there is nothing to report.

```markdown
## Handover: <task title> (<task id>)

**Status:** <Done | In progress | Blocked> as of <date and time, with time zone>

### Goal
<One or two sentences: what this work is for and what "done" means.>

### State
| Piece of work | State | Where |
|---|---|---|
| <what> | <Done / In progress / Not started> | <path, branch, id> |

### Evidence
- <claim> — checked by <command or method>, result: <what was observed>
- Not checked: <anything claimed above without verification>

### Decisions
- <decision> — because <reason>; instead of <alternative turned down>

### Open problems and risks
- <problem or risk> — <what is known, what was tried>

### Next steps
1. <first action, startable immediately: command or file>
2. <next action>

### Needs from others
- <question or approval> — from <who>
```

## A filled-in example

```markdown
## Handover: Export invoices as CSV (TASK-412)

**Status:** In progress as of 2026-03-04 16:20 UTC

### Goal
Let finance download a month of invoices as CSV from the billing page. Done means
the file opens in a spreadsheet with correct totals for a month with 10,000+ invoices.

### State
| Piece of work | State | Where |
|---|---|---|
| CSV writer | Done | `billing/export/csv.rs`, branch `task-412-csv` |
| Download endpoint | In progress | `billing/api/export.rs` (streams, no auth check yet) |
| Button on billing page | Not started | — |

### Evidence
- CSV writer handles quotes, commas and newlines — checked by `cargo test -p billing export::`, result: 14 passed, 0 failed.
- Not checked: memory use on large months. Largest test fixture is 500 rows.

### Decisions
- Stream rows instead of building the file in memory — because March 2025 has 41,000 invoices; instead of the simpler collect-then-write.

### Open problems and risks
- Totals are rounded per row; finance may expect rounding on the sum. Not confirmed either way.

### Next steps
1. Add the permission check to `export_invoices` in `billing/api/export.rs` (see how `list_invoices` does it).
2. Add a 50,000-row fixture and measure peak memory.
3. Add the button.

### Needs from others
- Rounding rule for totals — from the finance lead.
```
