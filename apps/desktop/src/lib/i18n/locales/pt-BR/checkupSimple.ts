export default {
  description: "Procura configurações arriscadas, backups antigos e trabalho parado. Ela só olha; nada muda até você clicar em uma correção.",
  start: "Execute para ver se algo precisa da sua atenção.",
  when: "Verificado: {when}.",
  allClear: "Tudo parece bem",
  incomplete: "Nada encontrado, mas nem tudo foi verificado",
  found: {"one": "{count} coisa para ver", "other": "{count} coisas para ver"},
  urgent: {"one": "{count} precisa de atenção em breve.", "other": "{count} precisam de atenção em breve."},
  skipped: {"one": "{count} verificação não pôde ser executada.", "other": "{count} verificações não puderam ser executadas."},
  checks: {"one": "O que foi verificado ({count})", "other": "O que foi verificado ({count})"},
  details: "Detalhes",
};
