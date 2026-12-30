//! Fields and messages of a simulator, ready for the templates.

use std::collections::BTreeMap;

use askama::filters::Safe;

use super::embedded_json;
use crate::{
    simulators::{
        fields::{Field, Kind},
        form::{Form, Listed},
    },
    web::{
        error::AppError,
        page::{Page, Plain},
    },
};

#[derive(Default)]
pub struct FieldView {
    pub name: String,
    pub label: String,
    pub help: String,
    pub info: String,
    pub unit: String,
    /// "number", "text", "date", "select" or "checkbox".
    pub control: &'static str,
    /// Keyboard to show on a phone, for a number.
    pub keyboard: &'static str,
    pub options: Listed,
    pub max_chars: usize,
    pub value: String,
    pub error: String,
    pub visible_if: String,
    pub without_js: String,
    /// A list next to the field: years or months.
    pub attached: Option<Box<FieldView>>,
    /// Shown when the household has this many young children.
    pub child: Option<usize>,
    /// Name of the form, for a field drawn outside it.
    pub form_id: &'static str,
}

impl FieldView {
    pub fn new(form: &Form, field: &Field) -> Self {
        let text = |key: &Option<String>| {
            let key = key.as_ref();
            key.map(|key| form.lang.text(key)).unwrap_or_default()
        };
        Self {
            label: form.short_label(field),
            help: text(&field.help),
            info: text(&field.info),
            unit: field
                .unit
                .map(|key| form.lang.text(key))
                .unwrap_or_default(),
            control: match field.kind {
                Kind::Number { .. } | Kind::Whole { .. } => "number",
                Kind::Date => "date",
                Kind::Choice(_) | Kind::List => "select",
                Kind::Flag => "checkbox",
                Kind::Text(_) | Kind::Hidden => "text",
            },
            keyboard: match field.kind {
                Kind::Whole { .. } => "numeric",
                Kind::Number { min: 0, .. } => "decimal",
                // The numeric keyboards of some phones have no minus sign.
                _ => "text",
            },
            options: form.options(field),
            max_chars: match field.kind {
                Kind::Text(max) => max,
                _ => 0,
            },
            value: form.typed(&field.name).to_owned(),
            error: form.mistake(&field.name).to_owned(),
            visible_if: field.visible_if.clone(),
            without_js: field
                .without_js
                .map(|key| form.lang.text(key))
                .unwrap_or_default(),
            attached: None,
            child: None,
            form_id: "",
            name: field.name.clone(),
        }
    }
}

/// The fields with these names, in this order.
pub fn views<S: AsRef<str>>(form: &Form, names: impl IntoIterator<Item = S>) -> Vec<FieldView> {
    let fields = names
        .into_iter()
        .filter_map(|name| form.field(name.as_ref()));
    fields.map(|field| FieldView::new(form, field)).collect()
}

/// What prevents a calculation, for the message above the results. The browser also writes each
/// message under its field, and opens the section that holds it.
pub struct Mistakes {
    pub listed: Vec<(String, String)>,
    pub by_field: Safe<String>,
}

impl Mistakes {
    pub fn new(form: &Form, listed: Vec<(String, String)>) -> Result<Self, AppError> {
        Ok(Self {
            listed,
            by_field: by_field(form)?,
        })
    }
}

fn by_field(form: &Form) -> Result<Safe<String>, AppError> {
    let mistakes = form
        .mistakes
        .iter()
        .filter(|mistake| !mistake.field.is_empty());
    let messages: BTreeMap<_, _> = mistakes
        .map(|mistake| (mistake.field.as_str(), mistake.message.as_str()))
        .collect();
    embedded_json(&messages)
}

/// One row of a table that has a column per regime, or per way of letting.
pub struct FigureRow {
    pub label: String,
    pub class: &'static str,
    /// One per column.
    pub values: Vec<String>,
}

/// Side by side on a wide screen. On a phone, one column at a time, as a list.
pub struct FigureTable {
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<FigureRow>,
    /// Column to highlight.
    pub best: Option<usize>,
}

impl FigureTable {
    pub fn is_best(&self, rank: impl Plain<usize>) -> bool {
        self.best == Some(rank.plain())
    }
}

impl FigureRow {
    /// In this column.
    pub fn value(&self, rank: impl Plain<usize>) -> &str {
        self.values.get(rank.plain()).map_or("", String::as_str)
    }
}

/// How a row of a [`FigureTable`] is made.
pub struct RowRule<T> {
    pub label: &'static str,
    pub class: &'static str,
    pub show: fn(&Page, &T) -> String,
}

pub fn figure_rows<T>(page: &Page, rules: &[&RowRule<T>], columns: &[&T]) -> Vec<FigureRow> {
    rules
        .iter()
        .map(|rule| FigureRow {
            label: page.t(rule.label),
            class: rule.class,
            values: columns
                .iter()
                .map(|column| (rule.show)(page, column))
                .collect(),
        })
        .collect()
}
