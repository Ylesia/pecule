//! Mails before a payment or a decision, for the subscriptions that ask for one. Unlike the
//! alerts about the prices, they hold a name and an amount.

use jiff::civil::Date;

use crate::{
    db::{
        self,
        budget::subscriptions::{self, Subscription},
    },
    domain::subscriptions::{reminder_due_date, should_send_reminder},
    i18n::Lang,
    mail::{self, Mail},
    state::AppState,
};

pub struct Reminder {
    /// The deadline or the payment it is about.
    pub due: Date,
    pub mail: Mail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Report {
    pub sent: usize,
    pub failed: usize,
}

/// The mail to send today about this subscription, if there is one.
fn prepare(
    subscription: &Subscription,
    today: Date,
    lang: Lang,
    public_url: Option<&str>,
) -> Option<Reminder> {
    let schedule = subscription.schedule();
    let deadline = subscription.decision_deadline;
    let due = reminder_due_date(&schedule, deadline, today);
    let days = i32::from(subscription.reminder_days);
    let due = due.filter(|_| should_send_reminder(due, days, subscription.last_reminder, today))?;

    let recurring = &subscription.recurring;
    // The subject of a mail is one line.
    let name = subscription
        .name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let date = lang.short_date(due);
    let is_deadline = deadline == Some(due);
    let subject_key = if is_deadline {
        "mail.reminder.decide_subject"
    } else {
        "mail.reminder.payment_subject"
    };
    let line = |key: &str, value: &str| lang.text_with(key, &[("value", value)]);
    let period = lang.text(&format!("budget.period.{}", recurring.frequency.code()));
    let amount = format!("{} {period}", lang.money(recurring.amount));
    let mut lines = vec![
        line("mail.reminder.subscription", &name),
        line("mail.reminder.amount", &amount),
    ];
    if is_deadline {
        lines.push(line("mail.reminder.decide_before", &date));
    }
    if let Some(payment) = schedule.next_payment(today) {
        lines.push(line(
            "mail.reminder.next_payment",
            &lang.short_date(payment),
        ));
    }
    let member = recurring.member_name.clone();
    let member = member.unwrap_or_else(|| lang.text("member.shared"));
    lines.push(line("mail.reminder.member", &member));
    if let Some(site) = public_url {
        let address = format!("{site}/budget/subscriptions/{}", subscription.id);
        lines.extend([String::new(), line("mail.reminder.link", &address)]);
    }
    lines.extend([String::new(), lang.text("mail.reminder.only_one")]);
    Some(Reminder {
        due,
        mail: Mail {
            kind: "reminder",
            subject: lang.text_with(subject_key, &[("name", &name), ("date", &date)]),
            text: lines.join("\n"),
        },
    })
}

/// The reminders of the day. Sends and writes nothing.
pub async fn due_today(state: &AppState) -> sqlx::Result<Vec<Reminder>> {
    let lang = db::settings::load(&state.db).await?.lang;
    let mut reminders = Vec::new();
    for subscription in subscriptions::with_reminder(&state.db).await? {
        let public_url = state.config.public_url.as_deref();
        reminders.extend(prepare(&subscription, state.today(), lang, public_url));
    }
    Ok(reminders)
}

/// Whether a mail server and a recipient are set.
pub fn can_send(state: &AppState) -> bool {
    let mail = state.config.mail.as_ref();
    mail.is_some_and(|server| !server.recipients.is_empty())
}

/// Sends the reminders of the day. One that fails is tried again the next day, until its date.
/// Without a mail server, nothing is sent nor marked: they leave once it is set.
pub async fn send(state: &AppState) -> sqlx::Result<Report> {
    if !can_send(state) {
        let due = due_today(state).await?.len();
        if due > 0 {
            tracing::warn!(
                due,
                "reminders waiting: SMTP_HOST or MAIL_ALERTS_TO is not set"
            );
        }
        return Ok(Report::default());
    }
    let lang = db::settings::load(&state.db).await?.lang;
    let mut report = Report::default();
    for subscription in subscriptions::with_reminder(&state.db).await? {
        match send_one(state, subscription.id, lang).await {
            Ok(None) => {}
            Ok(Some(true)) => report.sent += 1,
            Ok(Some(false)) => report.failed += 1,
            Err(error) => {
                tracing::error!(id = subscription.id, %error, "reminder failed");
                report.failed += 1;
            }
        }
    }
    Ok(report)
}

/// None when there is nothing to send. The subscription is locked while the mail leaves: the
/// worker and the command never send it twice.
async fn send_one(state: &AppState, id: i64, lang: Lang) -> sqlx::Result<Option<bool>> {
    let mut tx = state.db.begin().await?;
    let Some(subscription) = subscriptions::lock_reminder(&mut tx, id).await? else {
        return Ok(None);
    };
    let public_url = state.config.public_url.as_deref();
    let today = state.today();
    let Some(reminder) = prepare(&subscription, today, lang, public_url) else {
        return Ok(None);
    };
    if !mail::send_alert(state.config.mail.as_ref(), &reminder.mail).await {
        return Ok(Some(false));
    }
    subscriptions::mark_reminded(&mut tx, id, reminder.due).await?;
    tx.commit().await?;
    Ok(Some(true))
}
