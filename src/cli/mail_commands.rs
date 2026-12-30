//! Commands about the mails. They write in English on the standard output; the mails are in the
//! language of the household.

use std::io::Write;

use anyhow::{Context, ensure};
use lettre::message::Mailbox;

use super::command_state;
use crate::{
    db,
    mail::{self, Mail},
    reminders,
};

fn say(text: impl std::fmt::Display) -> anyhow::Result<()> {
    writeln!(std::io::stdout(), "{text}")?;
    Ok(())
}

pub async fn test(to: Vec<Mailbox>) -> anyhow::Result<()> {
    let state = command_state().await?;
    let server = state.config.mail.as_ref();
    let server = server.context("SMTP_HOST is not set: no mail can leave")?;
    let to = if to.is_empty() {
        &server.recipients
    } else {
        &to
    };
    ensure!(
        !to.is_empty(),
        "nobody to write to: set MAIL_ALERTS_TO or add --to"
    );
    let lang = db::settings::load(&state.db).await?.lang;
    let relay = format!("{}:{}", server.host, server.port);
    let values = [
        ("date", lang.short_date_time(&state.now())),
        ("server", relay.clone()),
        ("sender", server.from.to_string()),
    ];
    let values = values
        .each_ref()
        .map(|(name, value)| (*name, value.as_str()));
    let mail = Mail {
        kind: "test",
        subject: lang.text("mail.test.subject"),
        text: lang.text_with("mail.test.text", &values),
    };
    mail::send(server, to, &mail)
        .await
        .with_context(|| format!("not sent through {relay}"))?;
    let names: Vec<_> = to.iter().map(ToString::to_string).collect();
    say(format_args!(
        "Sent through {relay} to {}.",
        names.join(", ")
    ))
}

pub async fn send_reminders(is_dry_run: bool) -> anyhow::Result<()> {
    let state = command_state().await?;
    if is_dry_run {
        let due = reminders::due_today(&state).await?;
        for reminder in &due {
            say(format_args!(
                "{}\n{}\n",
                reminder.mail.subject, reminder.mail.text
            ))?;
        }
        return say(format_args!(
            "Dry run: {} due today, nothing is sent.",
            due.len()
        ));
    }
    ensure!(
        reminders::can_send(&state),
        "SMTP_HOST or MAIL_ALERTS_TO is not set"
    );
    let report = reminders::send(&state).await?;
    ensure!(
        report.failed == 0,
        "{} sent, {} failed: see the messages above",
        report.sent,
        report.failed
    );
    say(format_args!("{} sent.", report.sent))
}
