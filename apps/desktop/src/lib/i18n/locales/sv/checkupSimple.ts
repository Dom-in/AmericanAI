export default {
  description: "Letar efter riskabla inställningar, gamla säkerhetskopior och arbete som fastnat. Den tittar bara; inget ändras förrän du klickar på en åtgärd.",
  start: "Kör den för att se om något behöver din uppmärksamhet.",
  when: "Kontrollerat {when}.",
  allClear: "Allt ser bra ut",
  incomplete: "Inget hittades, men allt kontrollerades inte",
  found: {"one": "{count} sak att titta på", "other": "{count} saker att titta på"},
  urgent: {"one": "{count} behöver åtgärdas snart.", "other": "{count} behöver åtgärdas snart."},
  skipped: {"one": "{count} kontroll kunde inte köras.", "other": "{count} kontroller kunde inte köras."},
  checks: {"one": "Vad som kontrollerades ({count})", "other": "Vad som kontrollerades ({count})"},
  details: "Detaljer",
};
