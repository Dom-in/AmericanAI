-- Per-account default model. NULL means "auto": the router chooses among the
-- account's discovered models for each request.
ALTER TABLE provider_accounts ADD COLUMN default_model TEXT;
