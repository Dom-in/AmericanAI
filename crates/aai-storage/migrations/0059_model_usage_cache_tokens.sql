-- Prompt-cache token counts per model request, as reported by the provider.
-- NULL means the provider did not report them (never 0 for "unknown").
-- Both are parts of input_tokens, which stays the whole prompt.
ALTER TABLE model_usage ADD COLUMN cache_read_tokens INTEGER;
ALTER TABLE model_usage ADD COLUMN cache_write_tokens INTEGER;
