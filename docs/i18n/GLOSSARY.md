# Translation glossary

One word per idea, in every namespace. When a string uses one of these ideas, use the term
below, so the same thing is not called two names on two screens. English is the source.

Polish and Swedish were reviewed for this list; the other columns are what the files use
today (marked `?` where a native reviewer should decide). See [README.md](README.md).

## Core terms

| English | Polish (pl) | Swedish (sv) | German (de) | Spanish (es) | French (fr) | Ukrainian (uk) | Portuguese (pt-BR) |
|---|---|---|---|---|---|---|---|
| Agents (the tab: connected accounts, keys, sign-ins) | Agenci (karta Agenci) | Agenter (fliken Agenter) | Agenten | Agentes | Agents | Агенти | Agentes |
| agent (one connection a model runs through) | agent | agent (en agent, agenten) | Agent | agente | agent | агент | agente |
| employee | pracownik | medarbetare | Mitarbeiter | empleado | employé | працівник | funcionário |
| company | firma | företag (ett företag, företaget) | Unternehmen | empresa | entreprise | компанія | empresa |
| boss (the company's top agent) | szef | vd (vd:n) | Chef | jefe | patron ? | керівник | chefe |
| CEO (role name) | prezes | vd | Geschäftsführer | director ejecutivo | PDG | генеральний директор | diretor executivo |
| manager (role name) | kierownik | chef | Manager | gerente | responsable | менеджер | gerente |
| director (role name) | dyrektor | direktör | Direktor | director | directeur | директор | diretor |
| approval / approve | zatwierdzenie / zatwierdź | godkännande / godkänn | Freigabe / freigeben | aprobación / aprobar | approbation / approuver | схвалення / схвалити | aprovação / aprovar |
| Reviews (area) | Przeglądy | Granskningar | Prüfungen | Revisiones | Validations | Перевірки | Revisões |
| fallback (agent) | agent zapasowy, agenci zapasowi | reservagent, reservagenter | Ersatzagent | agente de respaldo | agent de secours | резервний агент | agente reserva |
| fallback order | kolejność zapasowa | reservordning | Ersatzreihenfolge | orden de respaldo | ordre de secours | резервний порядок | ordem de reserva |
| work branch | gałąź robocza | arbetsgren | Arbeitszweig | rama de trabajo | branche de travail | робоча гілка | branch de trabalho |
| branch (git) | gałąź | gren | Branch | rama | branche | гілка | branch |
| pull request | pull request (PR) | pull request (PR) | Pull-Request | pull request | pull request | пул-реквест (PR) | pull request |
| repository | repozytorium | kodförråd | Repository | repositorio | dépôt | репозиторій | repositório |
| keep up to date (a project copy) | aktualizuj na bieżąco | håll uppdaterad | aktuell halten | mantener actualizado | garder à jour | підтримувати в актуальному стані | manter atualizado |
| update (app update) | aktualizacja | uppdatering | Update | actualización | mise à jour | оновлення | atualização |
| emergency stop | zatrzymanie awaryjne | nödstopp | Notstopp | parada de emergencia | arrêt d'urgence | аварійна зупинка | parada de emergência |
| engage / release (the stop) | włącz / zwolnij | aktivera / släpp | auslösen / aufheben | activar / liberar | activer / lever | увімкнути / зняти | acionar / liberar |
| token | token (1 token, 2 tokeny, 5 tokenów) | token (1 token, 2 tokens) | Token | token | token | токен | token |
| budget | budżet | budget | Budget | presupuesto | budget | бюджет | orçamento |
| sign in / signed in | zaloguj się / zalogowano | logga in / inloggad | anmelden / angemeldet | iniciar sesión | se connecter / connecté | увійти / вхід виконано | entrar / conectado |
| sign out | wyloguj się | logga ut | abmelden | cerrar sesión | se déconnecter | вийти | sair |
| subscription | subskrypcja | prenumeration | Abonnement | suscripción | abonnement | підписка | assinatura |
| API key | klucz API | API-nyckel | API-Schlüssel | clave de API | clé API | ключ API | chave de API |
| provider / vendor | dostawca | leverantör | Anbieter | proveedor | fournisseur | постачальник | provedor |
| account | konto | konto | Konto | cuenta | compte | обліковий запис | conta |
| model | model | modell | Modell | modelo | modèle | модель | modelo |
| run (one piece of agent work) | przebieg | körning | Lauf | ejecución | exécution | запуск | execução |
| task | zadanie | uppgift | Aufgabe | tarea | tâche | завдання | tarefa |
| cooldown | przerwa | paus | Abkühlphase | enfriamiento | temporisation | пауза | pausa |
| passphrase | hasło | lösenfras | Passphrase | frase de contraseña | phrase secrète | парольна фраза | frase secreta |
| template | szablon | mall | Vorlage | plantilla | modèle | шаблон | modelo |
| skill | umiejętność | färdighet | Skill | habilidad | compétence | навичка | habilidade |
| Activity | Aktywność | Aktivitet | Aktivität | Actividad | Activité | Активність | Atividade |
| audit log | dziennik audytu | granskningslogg | Prüfprotokoll | registro de auditoría | journal d'audit | журнал аудиту | log de auditoria |

## Polish notes

- Address the user as **ty**, lower case in running text (`twoje`, `ciebie`), never `Twój`/`Pan`.
- Avoid forms that assume the user's gender. Not `Przeczytałem`, `Zapisałem`, `jesteś zalogowany`,
  `Zrobię to sam`; use impersonal or neutral forms: `Rozumiem…`, `Kod jest zapisany`,
  `po zalogowaniu`, `Zrobię to samodzielnie`.
- Buttons are imperatives (`Zapisz`, `Anuluj`); progress is a verbal noun (`Wczytywanie…`,
  `Oczekiwanie na…`), not first person (`Czekam…`).
- A name from a parameter cannot be declined. Put it after a colon or in the nominative:
  `{name}: prompty rzadko trafiają do pamięci podręcznej`, not `Prompty {name}…`.
- Counts need a plural message `{one, few, many, other}`: 1 plik, 2 pliki, 5 plików, 22 pliki,
  12 plików; `other` is for fractions (1,5 pliku). A plain string with `{count}` and a noun is
  only safe as `Etykieta: {count}`.
- Quotes: „…”.

## Swedish notes

- Address the user as **du**. Sentence case, as in English.
- `{name}s` breaks on names that end in s or a symbol; write `för {name}` / `från {name}` instead.
- The company's top agent is **vd** (Chefen in the wizard becomes vd:n); `chef` is the
  manager role, so the two never collide.
- Counts need `{one, other}`: 1 token / 2 tokens, 1 konto / 2 konton.
- Quotes: ”…”.

## German notes

- Address the user formally as **Sie** (`Ihr`, `Ihnen`), never `du`/`dein`. Instructions are
  `Wählen Sie …`, `Prüfen Sie …`; progress is a noun or passive (`Discord wird geprüft`, `Warten auf …`).
- Company is always **Unternehmen** (das Unternehmen, Unternehmensname, Unternehmensrichtlinie), not `Firma`.
