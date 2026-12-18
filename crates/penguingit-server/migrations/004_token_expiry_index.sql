-- Lets the hourly cleanup find expired tokens without scanning the table.
CREATE INDEX IF NOT EXISTS idx_tokens_expires_at ON tokens (expires_at);
