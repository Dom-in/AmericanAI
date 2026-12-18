-- What set a task status change in motion on the actor's behalf (crate
-- aai-tasks, `Origin`): `automation:<id>`, `worker`, `planner`, `run:<id>`.
-- NULL when the acting handle named none, as for every row written before
-- this column existed. Purely additive.
ALTER TABLE task_status_history ADD COLUMN origin TEXT;
