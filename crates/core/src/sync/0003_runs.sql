-- The next pull gives the runs that wait for an answer, also the old ones.
UPDATE meta SET value = '' WHERE key = 'cursor';
