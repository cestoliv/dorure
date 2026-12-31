//! Password hashes, and the limit on wrong passwords.

use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::Mutex,
    time::{Duration, Instant},
};

use argon2::{Argon2, PasswordHasher, PasswordVerifier, password_hash::phc::PasswordHash};
use tokio::{
    sync::{Semaphore, SemaphorePermit},
    task::spawn_blocking,
    time::timeout,
};

use crate::error::Error;

/// Each hash takes 19 MiB and a full core, so few run at once.
static SLOTS: Semaphore = Semaphore::const_new(4);

/// Checked when there is no account, so that both cases take the same time. It has the default
/// parameters, as every stored hash.
const DUMMY: &str = "$argon2id$v=19$m=19456,t=2,p=1$ZG9ydXJlLWR1bW15LXNhbA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/// The right to hash once.
pub struct Slot(#[expect(dead_code, reason = "its drop frees the slot")] SemaphorePermit<'static>);

/// Waits for a slot, or refuses after 5 seconds.
pub async fn slot() -> Result<Slot, Error> {
    let permit = timeout(Duration::from_secs(5), SLOTS.acquire())
        .await
        .map_err(|_| Error::too_many_attempts())?
        .expect("nothing closes the semaphore");
    Ok(Slot(permit))
}

/// The slot stays taken until the work ends, also when the client leaves before.
async fn in_slot<T: Send + 'static>(slot: Slot, work: impl FnOnce() -> T + Send + 'static) -> T {
    let done = spawn_blocking(move || {
        let _slot = slot;
        work()
    });
    done.await.expect("hashing does not panic")
}

/// Refuses a password that is too short or too long.
pub async fn hash(password: String) -> Result<String, Error> {
    if !(12..=256).contains(&password.chars().count()) {
        return Err(Error::unprocessable(
            "invalid",
            "a password has 12 to 256 characters",
        ));
    }
    let hash = in_slot(slot().await?, move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .expect("the default parameters are valid")
            .to_string()
    });
    Ok(hash.await)
}

/// Without a stored hash it does the same work and gives false. The caller takes the slot, so that it
/// can count the attempt in between: one that gets no slot does not count.
pub async fn verify(slot: Slot, password: String, stored: Option<String>) -> bool {
    in_slot(slot, move || {
        let matches = PasswordHash::new(stored.as_deref().unwrap_or(DUMMY)).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        });
        matches && stored.is_some()
    })
    .await
}

const WINDOW: Duration = Duration::from_mins(15);
const LIMIT: u32 = 10;
const MAX_EMAILS: usize = 1_000_000;

/// The attempts for each email in the current window. The keys are hashes with a random state, so
/// a long email takes no more memory than a short one, and nobody can choose emails that collide.
// ponytail: one window for all emails, so a burst across its edge gets twice the limit. A flood of
// a million emails clears every count, and so does a restart. Move it to a table if that matters.
pub struct Attempts {
    random: RandomState,
    window: Mutex<(Instant, HashMap<u64, u32>)>,
}

impl Default for Attempts {
    fn default() -> Self {
        Self {
            random: RandomState::new(),
            window: Mutex::new((Instant::now(), HashMap::new())),
        }
    }
}

impl Attempts {
    /// Counts an attempt, or refuses it. It runs before the hash, so that attempts at the same
    /// time all count. `email` is lower-cased by Postgres, as in the lookup of the account. Rust
    /// folds some letters in another way, and then one account would have several counts.
    pub fn check(&self, email: &str) -> Result<(), Error> {
        self.check_at(email, Instant::now())
    }

    fn check_at(&self, email: &str, now: Instant) -> Result<(), Error> {
        let mut window = self.window.lock().expect("no panic while locked");
        let (start, counts) = &mut *window;
        if now.duration_since(*start) >= WINDOW {
            *start = now;
            counts.clear();
        } else if counts.len() >= MAX_EMAILS {
            counts.clear();
        }
        let count = counts.entry(self.random.hash_one(email)).or_default();
        if *count == LIMIT {
            return Err(Error::too_many_attempts());
        }
        *count += 1;
        Ok(())
    }

    /// `email` is as in `check`.
    pub fn clear(&self, email: &str) {
        let mut window = self.window.lock().expect("no panic while locked");
        window.1.remove(&self.random.hash_one(email));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With other parameters, the time of an answer tells whether an account exists.
    #[test]
    fn the_dummy_costs_as_much_as_a_real_hash() {
        let dummy = PasswordHash::new(DUMMY).unwrap();
        let real = Argon2::default().hash_password(b"correct horse").unwrap();
        assert_eq!(dummy.algorithm, real.algorithm);
        assert_eq!(dummy.version, real.version);
        assert_eq!(dummy.params, real.params);
        let lengths = |hash: &PasswordHash| {
            (
                hash.salt.as_ref().unwrap().len(),
                hash.hash.as_ref().unwrap().len(),
            )
        };
        assert_eq!(lengths(&dummy), lengths(&real));
    }

    #[test]
    fn attempts_are_counted_for_each_email_and_window() {
        let attempts = Attempts::default();
        let start = Instant::now();
        for _ in 0..LIMIT {
            attempts.check_at("olive", start).unwrap();
        }
        assert!(attempts.check_at("olive", start).is_err());
        attempts.check_at("basil", start).unwrap();
        attempts.clear("olive");
        for _ in 0..LIMIT {
            attempts.check_at("olive", start).unwrap();
        }
        let almost = start + Duration::from_secs(14 * 60 + 59);
        assert!(attempts.check_at("olive", almost).is_err());
        attempts.check_at("olive", start + WINDOW).unwrap();
        assert_eq!(attempts.window.lock().unwrap().1.len(), 1);
    }

    #[test]
    fn the_attempts_have_a_bounded_size() {
        let attempts = Attempts::default();
        attempts.window.lock().unwrap().1 = (0..MAX_EMAILS as u64).map(|key| (key, 1)).collect();
        attempts.check("olive").unwrap();
        assert_eq!(attempts.window.lock().unwrap().1.len(), 1);
    }
}
