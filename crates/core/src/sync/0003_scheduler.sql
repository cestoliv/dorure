-- `Task` has a new required field. The rows stay, because the device can be offline. The next pull
-- gives them again, with what the server knows.
UPDATE entities SET base = json_set(base, '$.reminders', json('[]')) WHERE kind = 'task' AND base IS NOT NULL;
UPDATE entities SET view = json_set(view, '$.reminders', json('[]')) WHERE kind = 'task' AND view IS NOT NULL;
UPDATE meta SET value = '' WHERE key = 'cursor';
