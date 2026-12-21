# Backups

A backup is a copy of your companies, employees, tasks, conversations and
workspace files that you can restore later. Open **More > Backups**.

## What is in a backup

- **Included:** companies, employees, tasks, projects, conversations, approvals,
  usage records, settings and the audit trail; files in company workspaces.
- **Not included:** build output and dependency folders in workspaces (target,
  node_modules), logs, and **API keys**. Keys stay in Windows Credential Manager and
  must be entered again on another computer.

## Make a backup

1. Choose **Back up now**.
2. Optionally tick **Encrypt this backup with a passphrase** and enter it twice.
   The passphrase is stored nowhere; without it the backup cannot be restored.
3. Confirm. The app keeps working while the copy is made, and the backup is
   verified.
4. **Backup made** shows where the file was written.

## Where backups are kept

**Where backups are kept** shows two folders: **Your backups** and **Safety
copies**. Both are inside the data folder, so a disk failure would take them too.

**Backups on this computer** lists every backup with when it was **Made**, its
**Kind**, **Size**, **Protection** (Encrypted or Not encrypted) and when it was
last **Verified**. Kinds:

| Kind | Made when |
|---|---|
| Made by you | You chose Back up now |
| Safety copy | Automatically, before a restore replaced your data |
| Before update | Automatically, before a new version updated the database format |

**Recent attempts** lists every backup attempt and its result.

## Copy a backup somewhere safe

1. Next to a backup, choose **Copy to folder**.
2. Type or paste the full path of an existing folder: another disk, a USB drive or
   a synced folder. This version has no folder picker.
3. Confirm. A file with the same name is never overwritten.

## Restore a backup

Restoring replaces your current data. It happens in two stages, and nothing
changes until the app restarts.

1. Choose **Restore** next to a backup. For a backup elsewhere, use **Restore from a
   file**: enter the full path of the `.aaibak` file and choose **Check and
   restore**.
2. Enter the passphrase if the backup is encrypted, then **Check this backup**. The
   backup is read and verified completely, and you see exactly what it would
   replace.
3. Read **Replace your current data with this backup?** If the app lock is on,
   enter **Your app passphrase**.
4. Type **RESTORE** to confirm and choose **Replace and prepare restart**. A
   safety copy of your current data is made first. (Choose **Keep my current
   data** to back out.)
5. Choose **Restart now**, or **Restart later**. Until you restart, the restore
   waits on the Backups screen under **A restore is waiting for a restart**, where
   you can **Cancel restore**. Anything changed until the restart is replaced too.

After the restart, **Restored at this start** confirms what was replaced.

- The data it replaced is kept on disk. Once you have checked the restored data,
  choose **Delete the replaced data**.
- If the restored data uses API keys this computer does not have, the panel names
  them. Enter them on **AI accounts**.

## No schedule

The app does not make backups on a schedule. The list knows a kind called **Scheduled**,
but no screen sets one up. Make a backup yourself from time to time, and before every
update.
