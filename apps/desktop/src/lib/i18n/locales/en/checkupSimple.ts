export default {
  description: "Looks for risky settings, old backups and stuck work. It only looks; nothing changes until you click a fix.",
  start: "Run it to see whether anything needs your attention.",
  when: "Checked {when}.",
  allClear: "Everything looks fine",
  incomplete: "Nothing found, but not everything was checked",
  found: {"one": "{count} thing to look at", "other": "{count} things to look at"},
  urgent: {"one": "{count} needs attention soon.", "other": "{count} need attention soon."},
  skipped: {"one": "{count} check could not run.", "other": "{count} checks could not run."},
  checks: {"one": "What was checked ({count})", "other": "What was checked ({count})"},
  details: "Details",
};
