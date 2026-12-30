//! Notices when a source stops working, and when it works again. One mail each time. They give
//! the source, the dates and the errors: no price, no quantity, no amount, no name of an asset.

use jiff::Timestamp;

use super::update::{Line, Outcome};
use crate::{
    db::{
        self,
        wealth::updates::{self, Activity, Incident},
    },
    domain::wealth::{kinds::UpdateCategory, silence::is_silent},
    i18n::Lang,
    mail::{self, Mail},
    state::AppState,
};

/// Errors written in a mail, at most.
const MAX_ERRORS: usize = 5;

/// Opens or closes the incident of each category, and sends the mails.
pub async fn check(state: &AppState) -> anyhow::Result<()> {
    let lang = db::settings::load(&state.db).await?.lang;
    let to_follow = updates::incidents_to_follow(&state.db).await?;
    // The mails about an incident that is over, when the mail server refused them an hour ago.
    for incident in to_follow
        .iter()
        .filter(|known| known.recovered_at.is_some())
    {
        announce_recovery(state, lang, incident, None).await?;
    }
    for category in UpdateCategory::ALL {
        let open = to_follow
            .iter()
            .find(|known| known.category == *category && known.recovered_at.is_none());
        check_category(state, lang, *category, open).await?;
    }
    Ok(())
}

async fn check_category(
    state: &AppState,
    lang: Lang,
    category: UpdateCategory,
    open: Option<&Incident>,
) -> anyhow::Result<()> {
    let db = &state.db;
    let now = state.now();
    let Activity {
        first_try,
        last_success,
    } = updates::activity(db, category).await?;
    if let Some(incident) = open {
        // `None < Some`: the first success ever closes the incident too.
        if last_success > incident.last_success {
            updates::close_incident(db, incident.id, now.timestamp()).await?;
            tracing::info!(category = category.code(), "price source works again");
            announce_recovery(state, lang, incident, last_success).await?;
        } else if !incident.alert_sent {
            announce_silence(state, lang, incident).await?;
        }
        return Ok(());
    }
    // Without a success in the log, count from the first try. Without a try, there is no incident.
    let Some(reference) = last_success.or(first_try) else {
        return Ok(());
    };
    if is_silent(category, reference, &now) {
        tracing::warn!(
            category = category.code(),
            since = %reference,
            "price source silent for more than a day"
        );
        let opened = updates::add_incident(db, category, last_success, now.timestamp()).await?;
        if let Some(incident) = opened {
            announce_silence(state, lang, &incident).await?;
        }
    }
    Ok(())
}

/// Writes the mails in the language of the household.
struct Writer<'a> {
    state: &'a AppState,
    lang: Lang,
    source: String,
}

impl<'a> Writer<'a> {
    fn new(state: &'a AppState, lang: Lang, category: UpdateCategory) -> Self {
        let source = lang.text(&format!("price_category.{}", category.code()));
        Self {
            state,
            lang,
            source,
        }
    }

    fn about_source(&self, key: &str) -> String {
        self.lang.text_with(key, &[("source", &self.source)])
    }

    fn time(&self, time: Option<Timestamp>) -> String {
        let Some(time) = time else {
            return self.lang.text("mail.incident.never");
        };
        let time = time.to_zoned_datetime(self.state.config.time_zone.clone());
        self.lang.short_date_time(&time)
    }

    fn dated(&self, key: &str, time: Option<Timestamp>) -> String {
        self.lang.text_with(key, &[("date", &self.time(time))])
    }
}

async fn announce_silence(state: &AppState, lang: Lang, incident: &Incident) -> anyhow::Result<()> {
    let writer = Writer::new(state, lang, incident.category);
    let text_key = match incident.category {
        UpdateCategory::Crypto => "mail.incident.silent",
        UpdateCategory::Stocks | UpdateCategory::Funds | UpdateCategory::ExchangeRates => {
            "mail.incident.silent_on_working_days"
        }
    };
    let mut lines = vec![
        writer.about_source(text_key),
        String::new(),
        writer.dated("mail.incident.last_success", incident.last_success),
    ];
    match updates::last_failure(&state.db, incident.category).await? {
        Some((started_at, report)) => {
            lines.push(writer.dated("mail.incident.last_failure", Some(started_at)));
            lines.extend(
                errors(&report, lang)
                    .into_iter()
                    .map(|error| format!("  - {error}")),
            );
        }
        None => lines.push(lang.text("mail.incident.no_failure")),
    }
    lines.extend([
        String::new(),
        lang.text("mail.incident.prices_stay"),
        lang.text("mail.incident.where"),
        String::new(),
        lang.text("mail.incident.only_one"),
    ]);
    let mail = Mail {
        kind: "price source",
        subject: writer.about_source("mail.incident.silent_subject"),
        text: lines.join("\n"),
    };
    if mail::send_alert(state.config.mail.as_ref(), &mail).await {
        updates::mark_alert_sent(&state.db, incident.id).await?;
    }
    Ok(())
}

/// Each different error of an update, without the names of the assets.
fn errors(report: &str, lang: Lang) -> Vec<String> {
    let lines: Vec<Line> = serde_json::from_str(report).unwrap_or_default();
    let mut errors = Vec::new();
    for line in lines {
        if let Outcome::Failed(problem) = line.outcome {
            let error = problem.text(lang);
            if !errors.contains(&error) {
                errors.push(error);
            }
        }
    }
    errors.truncate(MAX_ERRORS);
    errors
}

/// `works_since` is the update that ended the incident, when it is known.
async fn announce_recovery(
    state: &AppState,
    lang: Lang,
    incident: &Incident,
    works_since: Option<Timestamp>,
) -> anyhow::Result<()> {
    // Nobody heard of the incident when the mail server refused every alert: nothing to say.
    let is_done = if incident.alert_sent {
        let writer = Writer::new(state, lang, incident.category);
        let works_since = works_since
            .or(incident.recovered_at)
            .or_else(|| Some(state.now().timestamp()));
        let lines = [
            writer.about_source("mail.incident.works"),
            String::new(),
            writer.dated("mail.incident.silent_since", incident.last_success),
            writer.dated("mail.incident.opened_at", Some(incident.opened_at)),
            writer.dated("mail.incident.works_since", works_since),
        ];
        let mail = Mail {
            kind: "price source",
            subject: writer.about_source("mail.incident.works_subject"),
            text: lines.join("\n"),
        };
        mail::send_alert(state.config.mail.as_ref(), &mail).await
    } else {
        true
    };
    if is_done {
        updates::mark_recovery_sent(&state.db, incident.id).await?;
    }
    Ok(())
}
