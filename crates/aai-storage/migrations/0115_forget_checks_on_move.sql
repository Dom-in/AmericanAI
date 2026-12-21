-- A tool check (0112) or a lab probe (0065) tells about the model on the
-- server it was asked on. When an account is moved to another server or
-- address, the same model name may be another model, so what was learned is
-- forgotten and the model counts as not checked again.

CREATE TRIGGER provider_accounts_moved_forget_checks
AFTER UPDATE OF base_url ON provider_accounts
WHEN OLD.base_url IS NOT NEW.base_url
BEGIN
    DELETE FROM model_tool_checks WHERE account_id = NEW.id;
    DELETE FROM model_probes WHERE account_id = NEW.id;
END;
