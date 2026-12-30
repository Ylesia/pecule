//! Tokens of the agents. A token exists in clear only once, when it is created.

use jiff::civil::Date;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use subtle::ConstantTimeEq;

use crate::{config::hex, db::agent};

pub const START: &str = "pecule_";
/// Enough to recognise a token, far too little to use it.
const PREFIX_LENGTH: usize = 12;
const RANDOM_BYTES: usize = 32;

/// To show once, never to store nor to write in a log: it has no `Debug`.
pub struct NewToken {
    pub token: String,
    pub hash: String,
    pub prefix: String,
}

impl NewToken {
    pub fn generate() -> Self {
        let token = format!("{START}{}", hex(&rand::random::<[u8; RANDOM_BYTES]>()));
        Self {
            hash: hash(&token),
            prefix: token[..PREFIX_LENGTH].to_owned(),
            token,
        }
    }
}

/// SHA-256 is enough: a token has 256 random bits, nobody chose it.
fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// Who calls, and what the token allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub token_id: i64,
    pub name: String,
    pub can_read_admin: bool,
    pub can_propose: bool,
}

/// Read again for each call: a token switched off stops working at once.
pub async fn identify(db: &PgPool, token: &str, today: Date) -> sqlx::Result<Option<Caller>> {
    let prefix = token.get(..PREFIX_LENGTH);
    let Some(prefix) = prefix.filter(|prefix| prefix.starts_with(START)) else {
        return Ok(None);
    };
    let hash = hash(token);
    let known = agent::candidates(db, prefix, today).await?.into_iter();
    let mut known = known.filter(|known| known.hash.as_bytes().ct_eq(hash.as_bytes()).into());
    Ok(known.next().map(|token| Caller {
        token_id: token.id,
        name: token.name,
        can_read_admin: token.can_read_admin,
        can_propose: token.can_propose,
    }))
}

/// An agent that sends its token as a parameter must not leave it in the log. What a token can
/// hold after its start is replaced.
pub fn mask(text: &str) -> String {
    const SHORTEST: usize = 8;
    let mut masked = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(START) {
        let (before, token) = rest.split_at(start + START.len());
        masked.push_str(before);
        let is_part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        let length = token.find(|c| !is_part(c)).unwrap_or(token.len());
        if length >= SHORTEST {
            masked.push('\u{2026}');
        } else {
            masked.push_str(&token[..length]);
        }
        rest = &token[length..];
    }
    masked.push_str(rest);
    masked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_tokens_are_never_the_same_and_are_not_stored_in_clear() {
        let (one, two) = (NewToken::generate(), NewToken::generate());
        assert_ne!(one.token, two.token);
        assert_eq!(one.token.len(), START.len() + 2 * RANDOM_BYTES);
        assert_eq!(one.hash.len(), 64);
        assert!(one.token.starts_with(&one.prefix) && !one.hash.contains(&one.token[7..]));
    }

    #[test]
    fn a_token_is_masked_wherever_it_is() {
        let token = NewToken::generate().token;
        assert_eq!(
            mask(&format!("a {token}, b \"{token}\"")),
            "a pecule_\u{2026}, b \"pecule_\u{2026}\""
        );
        assert_eq!(mask("pecule_short and pecule_"), "pecule_short and pecule_");
        assert_eq!(mask("nothing"), "nothing");
    }
}
