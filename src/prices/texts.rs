//! What went wrong, in words.

use super::Problem;
use crate::i18n::Lang;

impl Problem {
    pub fn text(&self, lang: Lang) -> String {
        match self {
            Self::NoSymbol => lang.text("price_source.no_symbol"),
            Self::MissingKey => lang.text("price_source.missing_key"),
            Self::YahooOff => lang.text("price_source.yahoo_off"),
            Self::NotANumber { symbol } => {
                lang.text_with("price_source.not_a_number", &[("symbol", symbol)])
            }
            Self::Unreachable => lang.text("price_source.unreachable"),
            Self::Refused { status, message } => {
                // Some refusals come with a normal status: their message says it all.
                let status = (*status != 200).then(|| format!("HTTP {status}"));
                let parts = status.into_iter().chain(Some(short(message)));
                let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
                lang.text_with("price_source.refused", &[("reason", &parts.join(", "))])
            }
            Self::Unreadable => lang.text("price_source.unreadable"),
            Self::UnknownSymbol { symbol } => {
                lang.text_with("price_source.unknown_symbol", &[("symbol", symbol)])
            }
            Self::NoPrice { symbol } => {
                lang.text_with("price_source.no_price", &[("symbol", symbol)])
            }
            Self::OtherCurrency { given, expected } => lang.text_with(
                "price_source.other_currency",
                &[("given", given), ("expected", expected)],
            ),
            Self::NotSaved => lang.text("price_source.not_saved"),
        }
    }
}

/// The message of a source, kept to a sentence or two.
fn short(message: &str) -> String {
    const LONGEST: usize = 200;
    let mut text: String = message.trim().chars().take(LONGEST).collect();
    if message.trim().chars().count() > LONGEST {
        text.push('\u{2026}');
    }
    text
}
