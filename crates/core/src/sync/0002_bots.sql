-- `Bot` has new required fields. The next pull gives the bots again.
DELETE FROM entities WHERE kind = 'bot';
UPDATE meta SET value = '' WHERE key = 'cursor';
