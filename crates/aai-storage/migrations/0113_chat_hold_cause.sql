-- Why a message in the chat waits or is held, as a code the screens put
-- into words in every language (aai-app team_chat HoldCause). `reason` stays
-- the app's English text, shown as detail and for rows from before this.
ALTER TABLE chat_deliveries ADD COLUMN cause TEXT;
