//! The fields of the simulators, described one by one: the pages draw them, one reader checks
//! them all, and the saved scenarios keep their values.

use rust_decimal::Decimal;

use crate::{
    format::{AMOUNT, Precision},
    i18n::Lang,
};

const AMOUNT_MAX: i64 = 99_999_999;

/// Rates of loans have three decimals: an insurance at 0.125 % is common.
const RATE: Precision = Precision {
    digits: 6,
    decimals: 3,
};

/// (value, key of its label)
pub type Options = &'static [(&'static str, &'static str)];

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Number {
        min: i64,
        max: i64,
        limit: Precision,
    },
    Whole {
        min: i64,
        max: i64,
    },
    Date,
    Choice(Options),
    /// A choice whose options come from the database: years, saved scenarios.
    List,
    Flag,
    /// At most this many characters.
    Text(usize),
    /// Never shown, never refused.
    Hidden,
}

/// Fields that exist several times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    None,
    /// "Partner1: dividends", from the list of names given to the form.
    Named(usize),
    /// The number is part of the label: "Child 2: childcare costs".
    Numbered(usize),
}

#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub is_required: bool,
    pub owner: Owner,
    /// Keys of the language files.
    pub label: String,
    pub short_label: Option<String>,
    pub help: Option<String>,
    pub info: Option<String>,
    pub unit: Option<&'static str>,
    /// Without JavaScript every field is shown: this says when it is of use.
    pub without_js: Option<&'static str>,
    /// When the field is shown, for example `situation:new;solve_for:payment|situation:current`:
    /// ";" is "and", "|" is "or", "," separates the accepted values. Empty: always. The browser
    /// reads the same rule.
    pub visible_if: String,
    /// Invented example, shown when the page opens. Decimals are written with a point.
    pub example: &'static str,
}

impl Field {
    fn new(module: &str, name: &str, kind: Kind) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            is_required: false,
            owner: Owner::None,
            label: format!("{module}.field.{name}"),
            short_label: None,
            help: None,
            info: None,
            unit: None,
            without_js: None,
            visible_if: String::new(),
            example: "",
        }
    }

    /// Euros, from zero.
    pub fn amount(module: &str, name: &str) -> Self {
        Self::number(module, name, AMOUNT_MAX).unit("unit.euro")
    }

    /// From zero to `max`, two decimals.
    pub fn number(module: &str, name: &str, max: i64) -> Self {
        let kind = Kind::Number {
            min: 0,
            max,
            limit: AMOUNT,
        };
        Self::new(module, name, kind)
    }

    pub fn signed_amount(module: &str, name: &str) -> Self {
        let kind = Kind::Number {
            min: -AMOUNT_MAX,
            max: AMOUNT_MAX,
            limit: AMOUNT,
        };
        Self::new(module, name, kind).unit("unit.euro")
    }

    /// A percentage with two decimals.
    pub fn percentage(module: &str, name: &str, max: i64) -> Self {
        Self::number(module, name, max).unit("unit.percent")
    }

    /// A percentage with three decimals.
    pub fn rate(module: &str, name: &str, max: i64) -> Self {
        let kind = Kind::Number {
            min: 0,
            max,
            limit: RATE,
        };
        Self::new(module, name, kind).unit("unit.percent")
    }

    pub fn whole(module: &str, name: &str, min: i64, max: i64) -> Self {
        Self::new(module, name, Kind::Whole { min, max })
    }

    pub fn date(module: &str, name: &str) -> Self {
        Self::new(module, name, Kind::Date)
    }

    pub fn choice(module: &str, name: &str, options: Options) -> Self {
        Self::new(module, name, Kind::Choice(options)).required()
    }

    pub fn list(module: &str, name: &str) -> Self {
        Self::new(module, name, Kind::List)
    }

    pub fn flag(module: &str, name: &str) -> Self {
        Self::new(module, name, Kind::Flag)
    }

    pub fn text(module: &str, name: &str, max_chars: usize) -> Self {
        Self::new(module, name, Kind::Text(max_chars))
    }

    pub fn hidden(module: &str, name: &str) -> Self {
        Self::new(module, name, Kind::Hidden)
    }

    #[must_use]
    pub fn required(mut self) -> Self {
        self.is_required = true;
        self
    }

    #[must_use]
    pub fn optional(mut self) -> Self {
        self.is_required = false;
        self
    }

    #[must_use]
    pub fn unit(mut self, key: &'static str) -> Self {
        self.unit = Some(key);
        self
    }

    /// With a line of help under it: `loan.field.x` is explained by `loan.help.x`.
    #[must_use]
    pub fn with_help(mut self) -> Self {
        self.help = Some(self.label.replacen(".field.", ".help.", 1));
        self
    }

    /// With an explanation behind an "i": `loan.info.x`.
    #[must_use]
    pub fn with_info(mut self) -> Self {
        self.info = Some(self.label.replacen(".field.", ".info.", 1));
        self
    }

    #[must_use]
    pub fn visible_if(mut self, rule: impl Into<String>) -> Self {
        self.visible_if = rule.into();
        self
    }

    #[must_use]
    pub fn without_js(mut self, key: &'static str) -> Self {
        self.without_js = Some(key);
        self
    }

    #[must_use]
    pub fn example(mut self, value: &'static str) -> Self {
        self.example = value;
        self
    }

    /// One of several identical fields: `prefix` starts its name in the form, not its texts.
    #[must_use]
    pub fn of(mut self, owner: Owner, prefix: &str) -> Self {
        self.name = format!("{prefix}_{}", self.name);
        self.owner = owner;
        self
    }

    /// With a shorter label for the page: `loan.short.x`.
    #[must_use]
    pub fn with_short_label(mut self) -> Self {
        self.short_label = Some(self.label.replacen(".field.", ".short.", 1));
        self
    }

    pub fn is_number(&self) -> bool {
        matches!(self.kind, Kind::Number { .. } | Kind::Whole { .. })
    }

    /// For a scenario saved without this field: an invented number must never enter a real one.
    pub fn neutral(&self) -> &'static str {
        match self.kind {
            Kind::Choice(_) => self.example,
            _ => "",
        }
    }

    /// A value as kept, "3.6", is typed "3,6" in French.
    pub fn as_typed(&self, kept: &str, lang: Lang) -> String {
        if self.is_number() && lang == Lang::Fr {
            kept.replace('.', ",")
        } else {
            kept.to_owned()
        }
    }

    /// Every key of the language files that this field uses.
    pub fn text_keys(&self) -> Vec<&str> {
        let options: Options = match self.kind {
            Kind::Choice(options) => options,
            _ => &[],
        };
        let owned = [&self.short_label, &self.help, &self.info];
        std::iter::once(self.label.as_str())
            .chain(owned.into_iter().flatten().map(String::as_str))
            .chain(self.unit)
            .chain(self.without_js)
            .chain(options.iter().map(|(_, key)| *key))
            .collect()
    }
}

/// A percentage as typed, 3.6, gives a fraction, 0.036.
pub fn fraction(percentage: Decimal) -> Decimal {
    percentage / Decimal::ONE_HUNDRED
}
