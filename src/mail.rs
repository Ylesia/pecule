//! Mails to the household: a source of prices that stays silent, the reminders of the
//! subscriptions. They go to the addresses of the configuration, through its mail server.

use std::time::Duration;

use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    address::Envelope,
    message::{Mailbox, header::ContentType},
    transport::smtp::authentication::Credentials,
};

use crate::config::{Encryption, MailServer};

const SUBJECT_PREFIX: &str = "[P\u{e9}cule] ";
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    /// What the log says of it: the subject can hold the name of a subscription.
    pub kind: &'static str,
    pub subject: String,
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("the mail cannot be written: {0}")]
    Content(#[from] lettre::error::Error),
    #[error("{0}")]
    Server(#[from] lettre::transport::smtp::Error),
}

fn transport(server: &MailServer) -> Result<AsyncSmtpTransport<Tokio1Executor>, MailError> {
    type Transport = AsyncSmtpTransport<Tokio1Executor>;
    let builder = match server.encryption {
        Encryption::None => Transport::builder_dangerous(&server.host),
        // Refuses to go on when the server does not offer it.
        Encryption::StartTls => Transport::starttls_relay(&server.host)?,
        Encryption::Tls => Transport::relay(&server.host)?,
    };
    let mut builder = builder.port(server.port).timeout(Some(TIMEOUT));
    if let Some((user, password)) = &server.login {
        let password = password.expose().to_owned();
        builder = builder.credentials(Credentials::new(user.clone(), password));
    }
    Ok(builder.build())
}

/// One mail for all the recipients.
pub async fn send(server: &MailServer, to: &[Mailbox], mail: &Mail) -> Result<(), MailError> {
    let mut builder = Message::builder()
        .from(server.from.clone())
        .subject(format!("{SUBJECT_PREFIX}{}", mail.subject))
        .header(ContentType::TEXT_PLAIN);
    for recipient in to {
        builder = builder.to(recipient.clone());
    }
    let message = builder.body(mail.text.clone())?;
    let recipients = to.iter().map(|recipient| recipient.email.clone()).collect();
    let envelope = Envelope::new(Some(server.from.email.clone()), recipients)?;
    transport(server)?
        .send_raw(&envelope, &message.formatted())
        .await?;
    Ok(())
}

/// Sends to the addresses of the configuration. True when there is nothing left to do: the mail
/// server accepted it, or there is none and the alert is in the log.
pub async fn send_alert(server: Option<&MailServer>, mail: &Mail) -> bool {
    let Some(server) = server.filter(|server| !server.recipients.is_empty()) else {
        tracing::warn!(
            subject = mail.subject,
            text = mail.text,
            "alert not sent: SMTP_HOST or MAIL_ALERTS_TO is not set"
        );
        return true;
    };
    match send(server, &server.recipients, mail).await {
        Ok(()) => {
            tracing::info!(kind = mail.kind, "mail sent");
            true
        }
        Err(error) => {
            tracing::error!(kind = mail.kind, %error, "mail not sent");
            false
        }
    }
}
