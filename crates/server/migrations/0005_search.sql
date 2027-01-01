CREATE EXTENSION IF NOT EXISTS unaccent;
CREATE TEXT SEARCH CONFIGURATION dorure (COPY = simple);
ALTER TEXT SEARCH CONFIGURATION dorure ALTER MAPPING FOR word, numword WITH unaccent, simple;

-- The words of a text, with one space between them. Without this, Postgres keeps a URL or a path
-- as one word. The cut keeps a row under the 1 MB limit of tsvector, because a write that passes it
-- fails. It comes after the normalization, which can make a text longer.
-- Postgres gives every word after the 16383rd the same position, and keeps 255 positions of a word,
-- so a phrase is not found beyond those.
CREATE FUNCTION search_words(text) RETURNS text LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
    RETURN regexp_replace(left(normalize($1, NFC), 100000), '[^[:alnum:]]+', ' ', 'g');

-- A word in a title counts more than one in a long text. The `_` is no word of any text. It keeps a
-- phrase from starting in the title and ending in the description.
ALTER TABLE tasks ADD COLUMN search tsvector NOT NULL GENERATED ALWAYS AS (
    setweight(to_tsvector('dorure', search_words(title)), 'A')
        || '_:1'::tsvector || to_tsvector('dorure', search_words(description_md))
) STORED;
CREATE INDEX tasks_search_idx ON tasks USING gin (search) WHERE deleted_at IS NULL;

ALTER TABLE comments ADD COLUMN search tsvector NOT NULL GENERATED ALWAYS AS (
    to_tsvector('dorure', search_words(body_md))
) STORED;
CREATE INDEX comments_search_idx ON comments USING gin (search) WHERE deleted_at IS NULL;
