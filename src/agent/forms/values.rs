//! Values of a proposal. Each has a single way to be written, whatever the language of the
//! household: "45.9", "2026-12-29", "2026-12", "true", or the value of an option.

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde_json::Value;

use crate::{
    format::{MINUS, Precision, read_date, read_month},
    i18n::Lang,
    web::{
        admin::editor::{Choice, Control, Input},
        form::{checkbox_value, explain},
        page::Page,
    },
};

/// Wider than any field: the form itself checks its own limits.
const WIDEST: Precision = Precision {
    digits: 26,
    decimals: 10,
};
/// Beyond, a JSON number read as a float is not exact any more.
const SAFE_DIGITS: usize = 15;
const SHOWN_OPTIONS: usize = 40;
const LONGEST_NUMBER: usize = 40;

/// The options of a list, without the empty one. None for another kind of field.
pub fn options(input: &Input) -> Option<impl Iterator<Item = &Choice>> {
    match &input.control {
        Control::Select(choices) | Control::Radio(choices) => {
            Some(choices.iter().filter(|choice| !choice.value.is_empty()))
        }
        _ => None,
    }
}

fn number_text(number: Decimal) -> String {
    if number.is_zero() {
        "0".to_owned()
    } else {
        number.normalize().to_string()
    }
}

/// For a stored value: whether it is a number when it has to be one.
pub(super) fn is_canonical(input: &Input, value: &str) -> bool {
    !matches!(input.control, Control::Decimal)
        || value.is_empty()
        || Decimal::from_str_exact(value).is_ok()
}

/// As a page writes it in its field.
pub fn to_page(input: &Input, value: &str, lang: Lang) -> String {
    match input.control {
        Control::Checkbox => checkbox_value(value == "true"),
        Control::Decimal if lang == Lang::Fr => value.replace('.', ","),
        _ => value.to_owned(),
    }
}

/// From the field of a page, or the message to show under it.
pub fn read_typed(input: &Input, typed: &str, lang: Lang) -> Result<String, String> {
    let typed = typed.trim();
    match input.control {
        Control::Checkbox => Ok((!typed.is_empty()).to_string()),
        Control::Decimal if !typed.is_empty() => lang
            .read_number(typed, WIDEST)
            .map(number_text)
            .map_err(|problem| explain(lang, problem, "form.bad_plain_number", WIDEST)),
        // A browser ends its lines with two characters.
        _ => Ok(typed.replace("\r\n", "\n")),
    }
}

/// The same for a value that the application wrote itself.
pub(super) fn to_canonical(input: &Input, value: &str, lang: Lang) -> String {
    read_typed(input, value, lang).unwrap_or_else(|_| value.to_owned())
}

/// For a person: names in place of numbers, and the format of the language.
pub fn readable(page: &Page, input: &Input, value: &str) -> String {
    if matches!(input.control, Control::Checkbox) {
        return page.t(if value == "true" {
            "admin.choice.yes"
        } else {
            "admin.choice.no"
        });
    }
    if let Control::Fixed(text) = &input.control {
        return text.clone();
    }
    if value.is_empty() {
        return page.t("agent.empty_value");
    }
    if let Some(mut options) = options(input) {
        return options.find(|option| option.value == value).map_or_else(
            || page.with("agent.unknown_option", "value", value),
            |option| option.label.clone(),
        );
    }
    let shown = match input.control {
        Control::Decimal => Decimal::from_str_exact(value)
            .ok()
            .map(|number| match input.name {
                "quantity" => page.quantity(number),
                _ => page.lang.exact_price(number),
            }),
        Control::Date => read_date(value).map(|date| page.date(date)),
        Control::Month => read_month(value).map(|month| page.month_year(month)),
        _ => None,
    };
    // A damaged value is shown as it is: the approval refuses it.
    shown.unwrap_or_else(|| value.to_owned())
}

/// A value sent by an agent. The message is for the agent, in English like the whole protocol.
pub fn normalise(input: &Input, sent: &Value) -> Result<String, String> {
    if matches!(input.control, Control::Checkbox) {
        return match sent {
            Value::Bool(is_ticked) => Ok(is_ticked.to_string()),
            Value::String(text) if ["true", "false"].contains(&text.trim()) => {
                Ok(text.trim().to_owned())
            }
            _ => Err("expected true or false.".to_owned()),
        };
    }
    let text = match sent {
        Value::Null => return Ok(String::new()),
        Value::String(text) => text.replace("\r\n", "\n").trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => return Err("expected a text or a number.".to_owned()),
    };
    let is_forbidden = |c: char| c.is_control() && !['\n', '\t'].contains(&c);
    if text.chars().any(is_forbidden) {
        return Err("a control character is not allowed.".to_owned());
    }
    if text.is_empty() {
        return Ok(text);
    }
    if let Some(options) = options(input) {
        return read_option(&options.collect::<Vec<_>>(), &text);
    }
    match input.control {
        Control::Decimal | Control::Whole => read_number(sent, &text),
        Control::Date => exact_date(&text)
            .map(|date| date.to_string())
            .ok_or_else(|| "expected a date, YYYY-MM-DD.".to_owned()),
        Control::Month => read_month(&text)
            .map(|_| text)
            .ok_or_else(|| "expected a month, YYYY-MM.".to_owned()),
        _ => Ok(text),
    }
}

fn exact_date(text: &str) -> Option<Date> {
    text.parse().ok()
}

/// 12.50, "12.50" and "12,50" are the same number. A point never separates thousands.
fn read_number(sent: &Value, text: &str) -> Result<String, String> {
    let bad = || "not a number. Expected: 12.50 or \"12.50\".".to_owned();
    let digits = text.chars().filter(char::is_ascii_digit).count();
    if sent.is_f64() && (digits > SAFE_DIGITS || text.contains('e')) {
        return Err("too many digits for a JSON number: send a text.".to_owned());
    }
    let plain: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            ',' => '.',
            MINUS => '-',
            other => other,
        })
        .collect();
    let is_plain = |c: char| c.is_ascii_digit() || c == '.' || c == '-';
    if plain.len() > LONGEST_NUMBER || !plain.chars().all(is_plain) {
        return Err(bad());
    }
    Decimal::from_str_exact(&plain)
        .map(number_text)
        .map_err(|_| bad())
}

/// By value first, then by exact name, in capital letters or not. "Groceries" is also found in
/// "Everyday · Groceries".
fn read_option(options: &[&Choice], text: &str) -> Result<String, String> {
    if options.iter().any(|option| option.value == text) {
        return Ok(text.to_owned());
    }
    let wanted = text.to_lowercase();
    let is_named = |option: &&&Choice| {
        let label = option.label.to_lowercase();
        label == wanted || label.rsplit(" \u{b7} ").next() == Some(&wanted)
    };
    let named: Vec<_> = options.iter().filter(is_named).copied().collect();
    if let [only] = named[..] {
        return Ok(only.value.clone());
    }
    let (problem, listed) = if named.is_empty() {
        ("unknown option. Possible", options)
    } else {
        (
            "this name is not unique, send the value. Possible",
            &named[..],
        )
    };
    let mut shown: Vec<_> = listed
        .iter()
        .take(SHOWN_OPTIONS)
        .map(|option| format!("{} = {}", option.value, option.label))
        .collect();
    if listed.len() > SHOWN_OPTIONS {
        shown.push("\u{2026}".to_owned());
    }
    if shown.is_empty() {
        shown.push("none".to_owned());
    }
    Err(format!("{problem}: {}.", shown.join("; ")))
}
