//! Passwords: hashing, checking, rules.

use std::sync::{Arc, LazyLock};

use anyhow::{Context, anyhow};
use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use rand::seq::IndexedRandom;
use tokio::sync::Semaphore;

pub const MIN_PASSWORD_CHARS: usize = 12;
/// Longer ones are refused before hashing: a huge password would only cost time.
pub const MAX_PASSWORD_BYTES: usize = 1024;
pub const MAX_USERNAME_CHARS: usize = 150;

/// Each hash uses 19 MiB of memory: no more than this many at the same time.
const PARALLEL_HASHES: usize = 4;

/// Hash of a password nobody has, checked when the account does not exist: the answer then
/// takes the same time, and does not tell which user names are real.
static UNKNOWN_ACCOUNT_HASH: LazyLock<Option<String>> =
    LazyLock::new(|| hash_now(&generate_password()).ok());

#[derive(Clone)]
pub struct PasswordHashing(Arc<Semaphore>);

impl Default for PasswordHashing {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(PARALLEL_HASHES)))
    }
}

impl PasswordHashing {
    pub async fn hash(&self, password: String) -> anyhow::Result<String> {
        self.run(move || hash_now(&password)).await?
    }

    /// `stored` is None when the account does not exist: the answer is then always false.
    pub async fn verify(&self, password: String, stored: Option<String>) -> anyhow::Result<bool> {
        self.run(move || {
            let exists = stored.is_some();
            let stored = stored
                .as_deref()
                .or(UNKNOWN_ACCOUNT_HASH.as_deref())
                .context("no hash to compare with")?;
            let parsed =
                PasswordHash::new(stored).map_err(|error| anyhow!("stored hash: {error}"))?;
            let matches = argon2()?
                .verify_password(password.as_bytes(), &parsed)
                .is_ok();
            Ok(matches && exists)
        })
        .await?
    }

    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> anyhow::Result<T> {
        let _permit = self.0.acquire().await?;
        Ok(tokio::task::spawn_blocking(work).await?)
    }
}

/// Argon2id with the settings advised by OWASP: 19 MiB, 2 passes, 1 thread.
fn argon2() -> anyhow::Result<Argon2<'static>> {
    let params = Params::new(19 * 1024, 2, 1, None).map_err(|error| anyhow!("argon2: {error}"))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn hash_now(password: &str) -> anyhow::Result<String> {
    let hash = argon2()?
        .hash_password(password.as_bytes())
        .map_err(|error| anyhow!("argon2: {error}"))?;
    Ok(hash.to_string())
}

/// Random password for the command line: 20 characters, none that look alike.
pub fn generate_password() -> String {
    const CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::rng();
    (0..20)
        .filter_map(|_| CHARS.choose(&mut rng))
        .map(|byte| char::from(*byte))
        .collect()
}

/// Letters, digits and `@ . + - _`.
pub fn is_valid_username(username: &str) -> bool {
    (1..=MAX_USERNAME_CHARS).contains(&username.chars().count())
        && username
            .chars()
            .all(|c| c.is_alphanumeric() || "@.+-_".contains(c))
}

/// Key of the error message, or None when the password is accepted.
pub fn password_problem(password: &str, username: &str) -> Option<&'static str> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        Some("password.too_short")
    } else if password.len() > MAX_PASSWORD_BYTES {
        Some("password.too_long")
    } else if password.to_lowercase() == username.to_lowercase() {
        Some("password.same_as_username")
    } else if password.chars().all(|c| password.starts_with(c)) {
        Some("password.too_simple")
    } else if password.bytes().all(|byte| byte.is_ascii_digit()) {
        Some("password.only_digits")
    } else if is_well_known(password, username) {
        Some("password.well_known")
    } else {
        None
    }
}

/// Words that attackers try first, alone or with digits and signs around: "Password2026!".
const WELL_KNOWN_WORDS: &[&str] = &[
    "abc",
    "admin",
    "administrateur",
    "administrator",
    "amour",
    "azerty",
    "azertyuiop",
    "baseball",
    "bienvenue",
    "bonjour",
    "changeme",
    "changezmoi",
    "chocolat",
    "default",
    "doudou",
    "dragon",
    "football",
    "iloveyou",
    "jetaime",
    "letmein",
    "login",
    "loulou",
    "marseille",
    "master",
    "monkey",
    "motdepasse",
    "pass",
    "password",
    "passwort",
    "pecule",
    "princess",
    "princesse",
    "qwerty",
    "qwertyuiop",
    "qwertz",
    "root",
    "secret",
    "soleil",
    "sunshine",
    "superman",
    "test",
    "welcome",
];
/// Keys pressed one after the other.
const KEY_RUNS: &[&str] = &[
    "abcdefghijklmnopqrstuvwxyz",
    "azertyuiopqsdfghjklmwxcvbn",
    "qwertyuiopasdfghjklzxcvbnm",
    "1234567890azertyuiop",
    "1234567890qwertyuiop",
    "1a2b3c4d5e6f7g8h9i",
    "1qaz2wsx3edc4rfv5tgb",
];

/// Only the passwords that are guessed in a few tries: the login limits stop the rest.
fn is_well_known(password: &str, username: &str) -> bool {
    let lower = password.to_lowercase();
    if KEY_RUNS.iter().any(|run| run.contains(&lower)) {
        return true;
    }
    // "p4ssw0rd" is no better than "password".
    let letters: String = lower
        .trim_matches(|c: char| !c.is_alphabetic())
        .chars()
        .map(|c| match c {
            '0' => 'o',
            '1' => 'i',
            '3' => 'e',
            '4' | '@' => 'a',
            '5' | '$' => 's',
            other => other,
        })
        .filter(|c| c.is_alphabetic())
        .collect();
    let name = username.to_lowercase();
    let name = name.trim_matches(|c: char| !c.is_alphabetic());
    // The same word several times is the same word.
    let is_made_of = |word: &str| !word.is_empty() && letters.replace(word, "").is_empty();
    is_made_of(name) || WELL_KNOWN_WORDS.iter().any(|word| is_made_of(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_password_is_checked_against_its_hash() {
        let passwords = PasswordHashing::default();
        let hash = passwords.hash("correct horse".to_owned()).await.unwrap();
        assert!(
            hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
            "{hash}"
        );
        let check = |typed: &str, stored: Option<&String>| {
            passwords.verify(typed.to_owned(), stored.cloned())
        };
        assert!(check("correct horse", Some(&hash)).await.unwrap());
        assert!(!check("wrong horse", Some(&hash)).await.unwrap());
        assert!(!check("correct horse", None).await.unwrap());
    }

    #[test]
    fn weak_passwords_are_refused() {
        assert_eq!(
            password_problem("short", "anna"),
            Some("password.too_short")
        );
        assert_eq!(
            password_problem("Anna.Example", "anna.example"),
            Some("password.same_as_username")
        );
        assert_eq!(
            password_problem("aaaaaaaaaaaaaa", "anna"),
            Some("password.too_simple")
        );
        assert_eq!(
            password_problem(&"ab".repeat(600), "anna"),
            Some("password.too_long")
        );
        assert_eq!(password_problem(&generate_password(), "anna"), None);
        assert_eq!(
            password_problem("192837465564738291", "anna"),
            Some("password.only_digits")
        );
        for known in [
            "Password2026!",
            "p4ssw0rd-2026",
            "passwordpassword",
            "AzertyUiopQsd",
            "1234567890az",
            "Anna-2026-2027",
            "motdepasse13",
        ] {
            assert_eq!(
                password_problem(known, "anna"),
                Some("password.well_known"),
                "{known}"
            );
        }
        for good in ["annas password", "blue horse 12", "first long password"] {
            assert_eq!(password_problem(good, "anna"), None, "{good}");
        }
    }

    #[test]
    fn usernames_have_a_limited_alphabet() {
        assert!(is_valid_username("anna.example+1@home_2-3"));
        for wrong in ["", "with space", "<b>", "a/b"] {
            assert!(!is_valid_username(wrong), "{wrong}");
        }
    }
}
