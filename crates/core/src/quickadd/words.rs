//! Splits a line into folded words, and reads phrases from them.

use unicode_normalization::{UnicodeNormalization as _, char::is_combining_mark};

use super::Span;

/// Lowercase, without accents, and with a straight apostrophe.
pub(super) fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c == '’' { '\'' } else { c })
        .collect()
}

#[derive(Debug)]
pub(super) struct Word<'a> {
    /// Byte range without the surrounding punctuation.
    pub start: usize,
    pub end: usize,
    /// The same range in UTF-16 code units.
    pub span: Span,
    pub text: &'a str,
    /// `text`, folded. An accented "à" stays apart from the English "a".
    pub norm: String,
    /// The punctuation around the word. A phrase stops there.
    pub lead: &'a str,
    pub tail: &'a str,
    /// The user turned this word back into plain text.
    pub plain: bool,
}

pub(super) fn split<'a>(input: &'a str, plain: &[Span]) -> Vec<Word<'a>> {
    let mut words = Vec::new();
    let (mut byte, mut unit) = (0, 0);
    for chunk in input.split_whitespace() {
        // `chunk` is a slice of `input`, so its address gives its offset.
        let chunk_start = chunk.as_ptr() as usize - input.as_ptr() as usize;
        let body = chunk.trim_start_matches(['(', '[', '{', '"', '\'', '«', '“', '‘']);
        let mut core = body.trim_end_matches([
            ',', '.', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '’', '»', '”', '…',
        ]);
        let mut norm = fold(core);
        if body[core.len()..].starts_with('.') && is_abbreviation(&norm) {
            core = &body[..=core.len()];
            // "p.m." reads as "pm".
            norm = norm.replace('.', "");
        } else if norm == "a" && !matches!(core, "a" | "A") {
            "à".clone_into(&mut norm);
        }
        let start = chunk_start + chunk.len() - body.len();
        let end = start + core.len();
        unit += utf16_len(&input[byte..start]);
        let span = Span {
            start: unit,
            end: unit + utf16_len(core),
        };
        (byte, unit) = (end, span.end);
        words.push(Word {
            start,
            end,
            span,
            text: core,
            norm,
            lead: &chunk[..chunk.len() - body.len()],
            tail: &body[core.len()..],
            plain: plain
                .iter()
                .any(|p| span.start < p.end && p.start < span.end),
        });
    }
    words
}

/// A short form whose dot belongs to the word.
fn is_abbreviation(word: &str) -> bool {
    word.ends_with("p.m")
        || word.ends_with("a.m")
        || [
            "lun", "mar", "mer", "jeu", "ven", "sam", "dim", "mon", "tue", "wed", "thu", "fri",
            "sat", "sun", "jan", "janv", "feb", "fev", "fevr", "apr", "avr", "jul", "juil", "aug",
            "sep", "sept", "oct", "nov", "dec",
        ]
        .contains(&word)
}

pub(super) fn utf16_len(text: &str) -> u32 {
    u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX)
}

/// A position in the words. It is `Copy`, so a grammar function tries a phrase
/// on a copy and keeps the original when the phrase does not match.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cursor<'a> {
    pub words: &'a [Word<'a>],
    /// Punctuation before this word does not end the phrase.
    begin: usize,
    first: usize,
    pub at: usize,
    /// How many bytes of the punctuation after the last word belong to a name.
    pub tail_read: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(words: &'a [Word<'a>], at: usize) -> Self {
        Self {
            words,
            begin: at,
            first: at,
            at,
            tail_read: 0,
        }
    }

    /// The next word, or `None` after punctuation and on a plain word.
    pub fn peek(&self) -> Option<&'a str> {
        if self.at > self.begin && !self.tail().is_empty() {
            return None;
        }
        self.words
            .get(self.at)
            .filter(|word| !word.plain && (self.at == self.first || word.lead.is_empty()))
            .map(|word| word.norm.as_str())
    }

    pub fn next(&mut self) -> Option<&'a str> {
        let word = self.peek()?;
        self.at += 1;
        Some(word)
    }

    /// The punctuation after the last word read.
    pub fn tail(&self) -> &'a str {
        self.at
            .checked_sub(1)
            .and_then(|last| self.words.get(last))
            .map_or("", |word| word.tail)
    }

    /// Reads on after `tail`, which otherwise ends the phrase.
    pub fn cross(&mut self, tail: &str) -> bool {
        let crosses = self.tail() == tail;
        if crosses {
            self.begin = self.at;
        }
        crosses
    }

    /// Reads "!" or ":" after a word. French puts a space before it.
    pub fn mark(&mut self, mark: &str) -> bool {
        if self.peek() == Some("") && self.words[self.at].tail == mark {
            self.at += 1;
        }
        self.cross(mark)
    }

    /// Reads the first phrase that matches.
    pub fn any(&mut self, phrases: &[&str]) -> bool {
        phrases.iter().any(|phrase| {
            let mut c = *self;
            let matches = phrase.split(' ').all(|word| match c.next() {
                Some("à") => word == "a",
                next => next == Some(word),
            });
            if matches {
                *self = c;
            }
            matches
        })
    }

    /// Runs `read` and moves only when it returns a value.
    pub fn attempt<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let mut c = *self;
        let value = read(&mut c)?;
        *self = c;
        Some(value)
    }
}
