-- What an owner's staffing override accepted: a JSON list of the warning codes
-- they were shown (aai-staffing `IneligibleReason::code`). It covers exactly
-- those. NULL: an override from before this column, which covers only
-- `unrated_boss`, the one thing overrides could be granted for then.
ALTER TABLE staffing_overrides ADD COLUMN accepts TEXT;
