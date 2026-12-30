//! Short messages shown once, on the page that follows an action.

use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::error::AppError;

const KEY: &str = "messages";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub is_error: bool,
    pub text: String,
}

impl Message {
    pub fn success(text: String) -> Self {
        Self {
            is_error: false,
            text,
        }
    }

    pub fn error(text: String) -> Self {
        Self {
            is_error: true,
            text,
        }
    }
}

pub async fn add(session: &Session, message: Message) -> Result<(), AppError> {
    let mut messages: Vec<Message> = session.get(KEY).await?.unwrap_or_default();
    messages.push(message);
    session.insert(KEY, messages).await?;
    Ok(())
}

/// The waiting messages, which are then forgotten.
pub async fn take(session: &Session) -> Result<Vec<Message>, AppError> {
    // Removing marks the session as changed, even when there is nothing: look first.
    let Some(messages) = session.get(KEY).await? else {
        return Ok(Vec::new());
    };
    session.remove_value(KEY).await?;
    Ok(messages)
}
