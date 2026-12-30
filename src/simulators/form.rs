//! Reads the values typed in the form of a simulator, and keeps what is wrong with them.

use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;

use super::fields::{Field, Kind, Owner};
use crate::{
    format::{AmountProblem, Precision, read_date},
    i18n::Lang,
};

/// Values of a form as a scenario keeps them, field by field: "3.6", "2016-03-05", "new".
pub type Inputs = BTreeMap<String, String>;

/// A box that is ticked, as browsers send it.
pub const TICKED: &str = "on";

/// (value, label)
pub type Listed = Vec<(String, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Number(Decimal),
    Whole(i64),
    Date(Date),
    Text(String),
}

/// Where the values of a form come from.
pub enum Source<'a> {
    /// The invented example.
    Example,
    /// Typed by someone, as sent by the browser.
    Typed(&'a dyn Fn(&str) -> String),
    /// A saved scenario. A field that it does not have takes its neutral value.
    Saved(&'a Inputs),
}

/// What a form needs to know besides its fields.
#[derive(Debug, Default, Clone)]
pub struct Surroundings {
    /// Names for [`Owner::Named`].
    pub owners: Vec<String>,
    /// Options of the fields of kind [`Kind::List`].
    pub lists: BTreeMap<&'static str, Listed>,
}

pub struct Mistake {
    /// Empty for a mistake of the whole form.
    pub field: String,
    pub message: String,
}

pub struct Form {
    pub lang: Lang,
    fields: &'static [Field],
    pub around: Surroundings,
    /// What the page shows, right or wrong.
    typed: BTreeMap<String, String>,
    values: BTreeMap<String, Value>,
    pub mistakes: Vec<Mistake>,
}

impl Form {
    pub fn read(
        lang: Lang,
        fields: &'static [Field],
        around: Surroundings,
        source: &Source<'_>,
    ) -> Self {
        let mut form = Self {
            lang,
            fields,
            around,
            typed: BTreeMap::new(),
            values: BTreeMap::new(),
            mistakes: Vec::new(),
        };
        for field in fields {
            let typed = match source {
                Source::Example => field.as_typed(field.example, lang),
                Source::Typed(get) => get(&field.name),
                Source::Saved(inputs) => {
                    let saved = inputs.get(&field.name).map(String::as_str);
                    field.as_typed(saved.unwrap_or_else(|| field.neutral()), lang)
                }
            };
            match form.check(field, &typed) {
                Ok(Some(value)) => {
                    form.values.insert(field.name.clone(), value);
                }
                Ok(None) => {}
                Err(message) => form.refuse(&field.name, message),
            }
            form.typed.insert(field.name.clone(), typed);
        }
        form
    }

    fn check(&self, field: &Field, typed: &str) -> Result<Option<Value>, String> {
        let text = |key| self.lang.text(key);
        if typed.is_empty() {
            return if field.is_required {
                Err(text("form.required"))
            } else {
                Ok(None)
            };
        }
        let within = |is_low: bool, is_high: bool, min: i64, max: i64| {
            let (key, limit) = if is_low {
                ("form.too_low", min)
            } else if is_high {
                ("form.too_high", max)
            } else {
                return Ok(());
            };
            Err(self.lang.text_with(key, &[("limit", &limit.to_string())]))
        };
        let value = match field.kind {
            Kind::Number { min, max, limit } => {
                let number = self
                    .lang
                    .read_number(typed, limit)
                    .map_err(|problem| self.explain(problem, limit))?;
                within(number < min.into(), number > max.into(), min, max)?;
                Value::Number(number)
            }
            Kind::Whole { min, max } => {
                let number = typed
                    .parse::<i64>()
                    .map_err(|_| text("form.not_a_whole_number"))?;
                within(number < min, number > max, min, max)?;
                Value::Whole(number)
            }
            Kind::Date => Value::Date(read_date(typed).ok_or_else(|| text("form.bad_date"))?),
            Kind::Choice(options) => {
                if !options.iter().any(|(value, _)| *value == typed) {
                    return Err(text("form.not_in_list"));
                }
                Value::Text(typed.to_owned())
            }
            Kind::List => {
                if !self.options(field).iter().any(|(value, _)| value == typed) {
                    return Err(text("form.not_in_list"));
                }
                Value::Text(typed.to_owned())
            }
            Kind::Text(max) => {
                let length = typed.chars().count();
                if length > max {
                    let (max, length) = (max.to_string(), length.to_string());
                    let values = [("max", max.as_str()), ("length", length.as_str())];
                    return Err(self.lang.text_with("form.too_long", &values));
                }
                if typed.contains('\0') {
                    return Err(text("form.bad_character"));
                }
                Value::Text(typed.to_owned())
            }
            Kind::Flag => Value::Text(TICKED.to_owned()),
            Kind::Hidden => Value::Text(typed.replace('\0', "")),
        };
        Ok(Some(value))
    }

    fn explain(&self, problem: AmountProblem, limit: Precision) -> String {
        let with_max = |key: &str, max: usize| {
            self.lang
                .text_with(key, &[("max", max.to_string().as_str())])
        };
        match problem {
            AmountProblem::Missing => self.lang.text("form.required"),
            AmountProblem::NotANumber => self.lang.text("form.bad_plain_number"),
            AmountProblem::Ambiguous => self.lang.text("form.ambiguous_number"),
            AmountProblem::TooManyDigits => with_max("form.too_many_digits", limit.digits),
            AmountProblem::TooManyDecimals => with_max("form.too_many_decimals", limit.decimals),
            AmountProblem::TooLarge => with_max("form.too_large", limit.digits - limit.decimals),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.mistakes.is_empty()
    }

    /// Keeps the first mistake of each field.
    pub fn refuse(&mut self, field: &str, message: String) {
        if field.is_empty() || !self.is_wrong(field) {
            self.mistakes.push(Mistake {
                field: field.to_owned(),
                message,
            });
        }
    }

    /// For a field that is not shown: its mistake must not block anything.
    pub fn forgive(&mut self, field: &str) {
        self.mistakes.retain(|mistake| mistake.field != field);
    }

    pub fn is_wrong(&self, field: &str) -> bool {
        self.mistakes.iter().any(|mistake| mistake.field == field)
    }

    /// The field counts as empty, and is not refused any more. What was typed stays shown.
    pub fn ignore(&mut self, field: &str) {
        self.forgive(field);
        self.values.remove(field);
    }

    /// Empty when the field is right.
    pub fn mistake(&self, field: &str) -> &str {
        let mut mistakes = self.mistakes.iter();
        mistakes
            .find(|mistake| mistake.field == field)
            .map_or("", |mistake| &mistake.message)
    }

    pub fn typed(&self, field: &str) -> &str {
        self.typed.get(field).map_or("", String::as_str)
    }

    pub fn fields(&self) -> &'static [Field] {
        self.fields
    }

    pub fn field(&self, name: &str) -> Option<&'static Field> {
        self.fields.iter().find(|field| field.name == name)
    }

    pub fn number(&self, field: &str) -> Option<Decimal> {
        match self.values.get(field) {
            Some(Value::Number(number)) => Some(*number),
            _ => None,
        }
    }

    /// Zero when the field is empty.
    pub fn amount(&self, field: &str) -> Decimal {
        self.number(field).unwrap_or_default()
    }

    /// The percentage typed, as a fraction. Zero when the field is empty.
    pub fn fraction(&self, field: &str) -> Decimal {
        super::fields::fraction(self.amount(field))
    }

    pub fn whole<T: TryFrom<i64>>(&self, field: &str) -> Option<T> {
        match self.values.get(field) {
            Some(Value::Whole(number)) => T::try_from(*number).ok(),
            _ => None,
        }
    }

    pub fn date(&self, field: &str) -> Option<Date> {
        match self.values.get(field) {
            Some(Value::Date(date)) => Some(*date),
            _ => None,
        }
    }

    /// Chosen option or text. Empty when there is none.
    pub fn text(&self, field: &str) -> &str {
        match self.values.get(field) {
            Some(Value::Text(text)) => text,
            _ => "",
        }
    }

    pub fn is(&self, field: &str, option: &str) -> bool {
        self.text(field) == option
    }

    pub fn is_ticked(&self, field: &str) -> bool {
        self.is(field, TICKED)
    }

    pub fn is_empty(&self, field: &str) -> bool {
        !self.values.contains_key(field)
    }

    /// Whether the choices made make this field useful, from its rule.
    pub fn is_shown(&self, field: &Field) -> bool {
        field.visible_if.is_empty()
            || field.visible_if.split('|').any(|group| {
                group.split(';').all(|condition| {
                    condition.split_once(':').is_some_and(|(name, accepted)| {
                        let chosen = self.text(name);
                        accepted.split(',').any(|value| value == chosen)
                    })
                })
            })
    }

    pub fn options(&self, field: &Field) -> Listed {
        match field.kind {
            Kind::Choice(options) => options
                .iter()
                .map(|(value, key)| ((*value).to_owned(), self.lang.text(key)))
                .collect(),
            Kind::List => {
                let listed = self.around.lists.get(field.name.as_str());
                listed.cloned().unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// Label for the list of mistakes, where nothing around says whose field it is.
    pub fn label(&self, field: &Field) -> String {
        match field.owner {
            Owner::None => self.lang.text(&field.label),
            Owner::Numbered(number) => self.numbered(&field.label, number),
            Owner::Named(rank) => {
                let label = self.lang.text(&field.label);
                let owner = self.around.owners.get(rank).map_or("", String::as_str);
                let values = [("owner", owner), ("label", &starting_small(&label))];
                self.lang.text_with("form.owned_label", &values)
            }
        }
    }

    /// Label next to the field, under the name of its owner.
    pub fn short_label(&self, field: &Field) -> String {
        let key = field.short_label.as_ref().unwrap_or(&field.label);
        match field.owner {
            Owner::Numbered(number) => self.numbered(key, number),
            Owner::None | Owner::Named(_) => self.lang.text(key),
        }
    }

    fn numbered(&self, key: &str, number: usize) -> String {
        self.lang
            .text_with(key, &[("number", number.to_string().as_str())])
    }

    /// (label of the field, or nothing, and message)
    pub fn labelled_mistakes(&self) -> Vec<(String, String)> {
        self.mistakes
            .iter()
            .map(|mistake| {
                let field = self.field(&mistake.field);
                let label = field.map(|field| self.label(field)).unwrap_or_default();
                (label, mistake.message.clone())
            })
            .collect()
    }

    /// What a scenario keeps of a valid form.
    pub fn to_inputs(&self) -> Inputs {
        let text = |field: &Field| match self.values.get(&field.name) {
            None => String::new(),
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::Whole(number)) => number.to_string(),
            Some(Value::Date(date)) => date.to_string(),
            Some(Value::Text(text)) => text.clone(),
        };
        self.fields
            .iter()
            .map(|field| (field.name.clone(), text(field)))
            .collect()
    }
}

/// "Dividends" is written "dividends" after a name; "PER" stays as it is.
fn starting_small(label: &str) -> String {
    let mut letters = label.chars();
    let first = letters.next();
    if letters.clone().next().is_some_and(char::is_uppercase) {
        return label.to_owned();
    }
    first
        .into_iter()
        .flat_map(char::to_lowercase)
        .chain(letters)
        .collect()
}
