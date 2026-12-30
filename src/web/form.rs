//! What a page sends, read field by field so that a mistake shows under its field.

use std::collections::BTreeMap;

use axum::{
    Form,
    extract::{FromRequest, Multipart, Request},
    http::{StatusCode, header},
};
use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::Deserialize;

use super::{csrf::MULTIPART, error::AppError};
use crate::{
    format::{AMOUNT, AmountProblem, Precision, read_date, read_month, read_number},
    i18n::Lang,
};

const FIRST_YEAR: i16 = 2000;
const LAST_YEAR: i16 = 2100;

/// Fields of a form or of an address. The same name can come several times.
#[derive(Debug, Default, Deserialize)]
#[serde(transparent)]
pub struct Fields(Vec<(String, String)>);

impl Fields {
    /// As if a page had sent them.
    pub fn new(values: impl IntoIterator<Item = (String, String)>) -> Self {
        Self(values.into_iter().collect())
    }

    /// Value of a field, trimmed; empty when it is missing.
    pub fn get(&self, name: &str) -> &str {
        self.raw(name).trim()
    }

    /// The same, spaces included.
    fn raw(&self, name: &str) -> &str {
        let last = self.0.iter().rfind(|(key, _)| key == name);
        last.map_or("", |(_, value)| value)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.trim()))
    }

    /// Every value sent under this name.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        let fields = self.0.iter().filter(move |(key, _)| key == name);
        fields.map(|(_, value)| value.trim())
    }

    pub fn number(&self, name: &str) -> Option<i64> {
        read_number(self.get(name))
    }

    pub fn month(&self, name: &str) -> Option<Date> {
        read_month(self.get(name))
    }
}

/// A form that may hold a file.
#[derive(Debug, Default)]
pub struct Submission {
    pub fields: Fields,
    /// Content of the file. None when none was chosen.
    pub file: Option<Vec<u8>>,
}

impl<S: Send + Sync> FromRequest<S> for Submission {
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppError> {
        let bad_request = AppError::Status(StatusCode::BAD_REQUEST);
        let kind = request.headers().get(header::CONTENT_TYPE);
        if !kind.is_some_and(|kind| kind.as_bytes().starts_with(MULTIPART.as_bytes())) {
            let Form(fields) = Form::from_request(request, state)
                .await
                .map_err(|_| bad_request)?;
            return Ok(Self { fields, file: None });
        }
        let refused = |error: axum::extract::multipart::MultipartError| {
            tracing::debug!(%error, "form with a file refused");
            AppError::Status(error.status())
        };
        let mut parts = Multipart::from_request(request, state)
            .await
            .map_err(|_| bad_request)?;
        let mut submission = Self::default();
        while let Some(part) = parts.next_field().await.map_err(refused)? {
            let name = part.name().unwrap_or_default().to_owned();
            // A file field left empty is sent too, without a name nor a content.
            if part.file_name().is_some() {
                let content = part.bytes().await.map_err(refused)?;
                if !content.is_empty() {
                    submission.file = Some(content.to_vec());
                }
            } else {
                let value = part.text().await.map_err(refused)?;
                submission.fields.0.push((name, value));
            }
        }
        Ok(submission)
    }
}

/// A form as shown: what was typed, and what is wrong with it.
#[derive(Debug, Default)]
pub struct FormState {
    values: BTreeMap<&'static str, String>,
    errors: BTreeMap<&'static str, String>,
}

impl FormState {
    pub fn new(values: impl IntoIterator<Item = (&'static str, String)>) -> Self {
        Self {
            values: values.into_iter().collect(),
            errors: BTreeMap::new(),
        }
    }

    pub fn value(&self, name: &str) -> &str {
        self.values.get(name).map_or("", String::as_str)
    }

    /// Whether an option is the chosen one.
    pub fn has(&self, name: &str, option: impl AsRef<str>) -> bool {
        self.value(name) == option.as_ref()
    }

    /// Empty when the field is right.
    pub fn error(&self, name: &str) -> &str {
        self.errors.get(name).map_or("", String::as_str)
    }

    pub fn values(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
    }

    pub fn errors(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.errors
            .iter()
            .map(|(name, message)| (*name, message.as_str()))
    }

    /// Keeps the first mistake of the field.
    pub fn refuse(&mut self, name: &'static str, message: String) {
        self.errors.entry(name).or_insert(message);
    }

    /// Fills a field that the page did not send.
    pub fn set(&mut self, name: &'static str, value: String) {
        self.values.insert(name, value);
    }

    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// Names of the fields whose value is not the same in `other`.
    pub fn changed_from(&self, other: &Self) -> Vec<&'static str> {
        let names = self.values.keys().chain(other.values.keys());
        let mut changed: Vec<_> = names
            .copied()
            .filter(|name| self.value(name) != other.value(name))
            .collect();
        changed.sort_unstable();
        changed.dedup();
        changed
    }
}

/// Reads the fields of a form one by one, and keeps the first mistake of each.
pub struct FormReader<'a> {
    pub lang: Lang,
    fields: &'a Fields,
    pub state: FormState,
}

impl<'a> FormReader<'a> {
    pub fn new(lang: Lang, fields: &'a Fields) -> Self {
        Self {
            lang,
            fields,
            state: FormState::default(),
        }
    }

    pub fn refuse(&mut self, name: &'static str, message: String) {
        self.state.refuse(name, message);
    }

    fn take(&mut self, name: &'static str) -> &'a str {
        let typed = self.fields.get(name);
        self.state.values.insert(name, typed.to_owned());
        typed
    }

    /// A box to tick. A browser sends nothing when it is not.
    pub fn checkbox(&mut self, name: &'static str) -> bool {
        let is_ticked = !self.fields.get(name).is_empty();
        self.state.values.insert(name, checkbox_value(is_ticked));
        is_ticked
    }

    /// As typed, spaces included. It never goes back to the page.
    pub fn password(&self, name: &str) -> &'a str {
        self.fields.raw(name)
    }

    /// The same checks as [`Self::number`], but nothing typed is an answer.
    pub fn optional_number(&mut self, name: &'static str, limit: Precision) -> Option<Decimal> {
        if self.take(name).is_empty() {
            return None;
        }
        self.number(name, limit)
    }

    pub fn whole_number(&mut self, name: &'static str, from: i32, to: i32) -> Option<i32> {
        let typed = self.required(name)?;
        let Ok(number) = typed.parse::<i64>() else {
            self.refuse(name, self.lang.text("form.not_a_whole_number"));
            return None;
        };
        let (key, limit) = if number < i64::from(from) {
            ("form.too_low", from)
        } else if number > i64::from(to) {
            ("form.too_high", to)
        } else {
            return i32::try_from(number).ok();
        };
        let limit = limit.to_string();
        self.refuse(name, self.lang.text_with(key, &[("limit", &limit)]));
        None
    }

    fn required(&mut self, name: &'static str) -> Option<&'a str> {
        let typed = self.take(name);
        if typed.is_empty() {
            self.refuse(name, self.lang.text("form.required"));
            return None;
        }
        Some(typed)
    }

    /// Whatever its sign. The caller decides about zero.
    pub fn amount(&mut self, name: &'static str) -> Option<Decimal> {
        let typed = self.take(name);
        match read_amount(self.lang, typed) {
            Ok(amount) => Some(amount),
            Err(message) => {
                self.refuse(name, message);
                None
            }
        }
    }

    /// A number of the wealth: quantity, price or amount.
    pub fn number(&mut self, name: &'static str, limit: Precision) -> Option<Decimal> {
        let typed = self.take(name);
        match self.lang.read_number(typed, limit) {
            Ok(number) => Some(number),
            Err(problem) => {
                let message = explain(self.lang, problem, "form.bad_number", limit);
                self.refuse(name, message);
                None
            }
        }
    }

    pub fn text(&mut self, name: &'static str, max_chars: usize) -> String {
        let typed = self.take(name);
        let length = typed.chars().count();
        if length > max_chars {
            let (max, length) = (max_chars.to_string(), length.to_string());
            let values = [("max", max.as_str()), ("length", length.as_str())];
            self.refuse(name, self.lang.text_with("form.too_long", &values));
        } else if typed.contains('\0') {
            self.refuse(name, self.lang.text("form.bad_character"));
        }
        typed.to_owned()
    }

    pub fn required_text(&mut self, name: &'static str, max_chars: usize) -> String {
        self.required(name);
        self.text(name, max_chars)
    }

    /// The option of a list that `find` recognises.
    pub fn choice<T>(
        &mut self,
        name: &'static str,
        find: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        self.choice_or(name, "form.not_in_list", find)
    }

    /// The same, with the text of `message_key` when the option is not in the list.
    pub fn choice_or<T>(
        &mut self,
        name: &'static str,
        message_key: &str,
        find: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let typed = self.required(name)?;
        let found = find(typed);
        if found.is_none() {
            self.refuse(name, self.lang.text(message_key));
        }
        found
    }

    /// The same as [`Self::choice`], but nothing chosen is an answer.
    pub fn optional_choice<T>(
        &mut self,
        name: &'static str,
        find: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        if self.take(name).is_empty() {
            return None;
        }
        self.choice(name, find)
    }

    pub fn month(&mut self, name: &'static str) -> Option<Date> {
        let typed = self.required(name)?;
        let month = read_month(typed);
        if month.is_none() {
            self.refuse(name, self.lang.text("form.bad_month"));
        }
        month
    }

    pub fn optional_month(&mut self, name: &'static str) -> Option<Date> {
        if self.take(name).is_empty() {
            return None;
        }
        self.month(name)
    }

    /// A whole number from 1 to 31.
    pub fn day_of_month(&mut self, name: &'static str) -> Option<i16> {
        let typed = self.required(name)?;
        let Ok(day) = typed.parse::<i64>() else {
            self.refuse(name, self.lang.text("form.not_a_whole_number"));
            return None;
        };
        let day = i16::try_from(day).ok().filter(|day| (1..=31).contains(day));
        if day.is_none() {
            self.refuse(name, self.lang.text("form.bad_day"));
        }
        day
    }

    /// A date between 2000 and 2100.
    pub fn date(&mut self, name: &'static str) -> Option<Date> {
        self.date_from(name, FIRST_YEAR)
    }

    /// The same, for what can be older.
    pub fn date_from(&mut self, name: &'static str, first_year: i16) -> Option<Date> {
        self.required(name)?;
        self.date_or_none(name, first_year)
    }

    pub fn optional_date(&mut self, name: &'static str) -> Option<Date> {
        self.date_or_none(name, FIRST_YEAR)
    }

    fn date_or_none(&mut self, name: &'static str, first_year: i16) -> Option<Date> {
        let typed = self.take(name);
        if typed.is_empty() {
            return None;
        }
        let Some(date) = read_date(typed) else {
            self.refuse(name, self.lang.text("form.bad_date"));
            return None;
        };
        // The calendar of the browser reads only this format.
        self.state.values.insert(name, date.to_string());
        if !(first_year..=LAST_YEAR).contains(&date.year()) {
            let (from, to) = (first_year.to_string(), LAST_YEAR.to_string());
            let values = [("from", from.as_str()), ("to", to.as_str())];
            self.refuse(name, self.lang.text_with("form.date_range", &values));
            return None;
        }
        Some(date)
    }
}

/// How [`FormState`] holds a box: "on" or nothing.
pub fn checkbox_value(is_ticked: bool) -> String {
    if is_ticked { "on" } else { "" }.to_owned()
}

pub fn read_amount(lang: Lang, typed: &str) -> Result<Decimal, String> {
    lang.read_amount(typed)
        .map_err(|problem| explain(lang, problem, "form.bad_amount", AMOUNT))
}

pub fn explain(lang: Lang, problem: AmountProblem, bad_key: &str, limit: Precision) -> String {
    let with_max =
        |key: &str, max: usize| lang.text_with(key, &[("max", max.to_string().as_str())]);
    match problem {
        AmountProblem::Missing => lang.text("form.required"),
        AmountProblem::NotANumber => lang.text(bad_key),
        AmountProblem::Ambiguous => lang.text("form.ambiguous_number"),
        AmountProblem::TooManyDigits => with_max("form.too_many_digits", limit.digits),
        AmountProblem::TooManyDecimals => with_max("form.too_many_decimals", limit.decimals),
        AmountProblem::TooLarge => with_max("form.too_large", limit.digits - limit.decimals),
    }
}
