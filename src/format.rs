//! Amounts, rates and dates written the way each language does, and amounts typed by people.

use std::borrow::Borrow;

use jiff::{ZonedDateTime, civil::Date};
use rust_decimal::Decimal;

use crate::{
    domain::{money::round, wealth::valuation::EURO},
    i18n::Lang,
};

/// Keeps a number and its unit, or its groups of digits, on one line.
const NO_BREAK_SPACE: char = '\u{a0}';
pub const MINUS: char = '\u{2212}';
/// From this amount on, the year page shows no cents.
const NO_CENTS_FROM: Decimal = Decimal::ONE_HUNDRED;

/// Digits accepted in a number, as in the database: `NUMERIC(digits, decimals)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Precision {
    pub digits: usize,
    pub decimals: usize,
}

pub const AMOUNT: Precision = Precision {
    digits: 14,
    decimals: 2,
};
pub const PRICE: Precision = Precision {
    digits: 20,
    decimals: 6,
};
pub const QUANTITY: Precision = Precision {
    digits: 20,
    decimals: 8,
};

/// Significant digits of a price under 1.
const SMALL_PRICE_DIGITS: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmountProblem {
    Missing,
    NotANumber,
    /// "1,234" in English: thousands, or decimals typed the French way?
    Ambiguous,
    TooManyDigits,
    TooManyDecimals,
    TooLarge,
}

impl Lang {
    /// Without sign: "1 234,56" or "1,234.56".
    fn digits(self, value: Decimal, decimals: u32) -> String {
        let (group, point) = match self {
            Self::En => (',', '.'),
            Self::Fr => (NO_BREAK_SPACE, ','),
        };
        let text = format!(
            "{:.*}",
            decimals as usize,
            round(value.abs(), decimals).normalize()
        );
        let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
        let mut out = String::with_capacity(text.len() + 6);
        for (index, digit) in whole.chars().enumerate() {
            if index > 0 && (whole.len() - index).is_multiple_of(3) {
                out.push(group);
            }
            out.push(digit);
        }
        if !fraction.is_empty() {
            out.push(point);
            out.push_str(fraction);
        }
        out
    }

    fn with_euro(self, digits: &str) -> String {
        match self {
            Self::En => format!("\u{20ac}{digits}"),
            Self::Fr => format!("{digits}{NO_BREAK_SPACE}\u{20ac}"),
        }
    }

    /// "1 234,56" for the tables, without the euro sign.
    pub fn number(self, value: Decimal) -> String {
        format!("{}{}", minus(value, 2), self.digits(value, 2))
    }

    pub fn money(self, value: Decimal) -> String {
        format!(
            "{}{}",
            minus(value, 2),
            self.with_euro(&self.digits(value, 2))
        )
    }

    /// Always with its sign: the effect of an entry on the budget.
    pub fn signed_money(self, value: Decimal) -> String {
        self.signed_money_in(value, EURO)
    }

    /// "500,00 USD" or "500.00 USD". In euros, the same as [`Lang::money`].
    pub fn money_in(self, value: Decimal, currency: &str) -> String {
        format!(
            "{}{}",
            minus(value, 2),
            self.with_currency(&self.digits(value, 2), currency)
        )
    }

    pub fn signed_money_in(self, value: Decimal, currency: &str) -> String {
        format!(
            "{}{}",
            sign(value),
            self.with_currency(&self.digits(value, 2), currency)
        )
    }

    fn with_currency(self, digits: &str, currency: &str) -> String {
        if currency == EURO {
            self.with_euro(digits)
        } else {
            format!("{digits}{NO_BREAK_SPACE}{currency}")
        }
    }

    /// No useless zeros, but at least `min_decimals`: "12,5" or "98,765432".
    fn exact(self, value: Decimal, min_decimals: u32) -> String {
        let decimals = value.normalize().scale().max(min_decimals);
        format!("{}{}", minus(value, decimals), self.digits(value, decimals))
    }

    pub fn quantity(self, value: Decimal) -> String {
        self.exact(value, 0)
    }

    /// With all its decimals, two at least: "85,40".
    pub fn exact_price(self, value: Decimal) -> String {
        self.exact(value, 2)
    }

    /// Two decimals from 1 on, six significant digits under it: "84 123,46" or "0,000123".
    pub fn price(self, value: Decimal) -> String {
        self.exact(shown_price(value), 2)
    }

    pub fn price_in(self, value: Decimal, currency: &str) -> String {
        let digits = self.price(value.abs());
        format!(
            "{}{}",
            minus(value, 28),
            self.with_currency(&digits, currency)
        )
    }

    pub fn signed_price_in(self, value: Decimal, currency: &str) -> String {
        let digits = self.price(value.abs());
        format!("{}{}", sign(value), self.with_currency(&digits, currency))
    }

    /// "+15,7 %", with one decimal. A dash when there is no rate.
    pub fn signed_percentage(self, value: Option<Decimal>) -> String {
        value.map_or_else(
            || self.percentage(None),
            |value| format!("{}{}", sign(value), self.percentage(Some(value.abs()))),
        )
    }

    /// For a form field, with two decimals at least. English fields have no comma between the
    /// thousands: alone, it could be read as a decimal one.
    pub fn typed_price(self, value: Decimal) -> String {
        self.typed(self.exact_price(value))
    }

    pub fn typed_quantity(self, value: Decimal) -> String {
        self.typed(self.quantity(value))
    }

    fn typed(self, mut text: String) -> String {
        if self == Self::En {
            text.retain(|c| c != ',');
        }
        text.replace(MINUS, "-")
    }

    /// One decimal. A dash when there is no rate.
    pub fn percentage(self, value: Option<Decimal>) -> String {
        value.map_or_else(|| "\u{2014}".to_owned(), |value| self.percent(value, 1))
    }

    /// "15,65 %" with two decimals.
    pub fn percent(self, value: Decimal, decimals: u32) -> String {
        let digits = self.digits(value, decimals);
        self.with_percent(&format!("{}{digits}", minus(value, decimals)))
    }

    /// 0.4525 gives "45,25 %" and 0.1 gives "10 %".
    pub fn rate(self, fraction: Decimal) -> String {
        self.with_percent(&self.quantity(fraction * Decimal::ONE_HUNDRED))
    }

    fn with_percent(self, digits: &str) -> String {
        match self {
            Self::En => format!("{digits}%"),
            Self::Fr => format!("{digits}{NO_BREAK_SPACE}%"),
        }
    }

    /// "2 751 €": rounded to the euro.
    pub fn whole_money(self, value: Decimal) -> String {
        let digits = self.with_euro(&self.digits(value, 0));
        format!("{}{digits}", minus(value, 0))
    }

    /// For the narrow cells of the year page: whole euros from 100 on.
    pub fn short_number(self, value: Decimal) -> String {
        if value.abs() < NO_CENTS_FROM {
            return self.number(value);
        }
        format!("{}{}", minus(value, 0), self.digits(value, 0))
    }

    /// The exact amount of a cell that [`Lang::short_number`] rounds; empty for the others.
    pub fn exact_amount(self, value: Option<Decimal>) -> String {
        value
            .filter(|value| value.abs() >= NO_CENTS_FROM)
            .map(|value| self.money(value))
            .unwrap_or_default()
    }

    /// For a form field: "-257,00" or "-257.00".
    pub fn typed_amount(self, value: Decimal) -> String {
        let text = format!("{value:.2}");
        match self {
            Self::En => text,
            Self::Fr => text.replace('.', ","),
        }
    }

    /// Reads "12,50", "12.50", "1 234,56" or "-257"; in English "1,234.56" too.
    pub fn read_number(self, typed: &str, limit: Precision) -> Result<Decimal, AmountProblem> {
        let mut text: String = typed
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| if c == MINUS { '-' } else { c })
            .collect();
        if text.is_empty() {
            return Err(AmountProblem::Missing);
        }
        if self == Self::En && has_english_groups(&text) {
            text.retain(|c| c != ',');
        }
        let is_ambiguous = self == Self::En && has_one_english_group(&text);
        let text = text.replace(',', ".");
        let unsigned = text.strip_prefix('-').unwrap_or(&text);
        let (whole, fraction) = match unsigned.split_once('.') {
            Some((_, "")) => return Err(AmountProblem::NotANumber),
            Some(parts) => parts,
            None => (unsigned, ""),
        };
        let only_digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
        if whole.is_empty() || !only_digits(whole) || !only_digits(fraction) {
            return Err(AmountProblem::NotANumber);
        }
        let whole_digits = whole.trim_start_matches('0').len();
        if whole_digits + fraction.len() > limit.digits {
            return Err(AmountProblem::TooManyDigits);
        }
        if fraction.len() > limit.decimals {
            return Err(AmountProblem::TooManyDecimals);
        }
        if whole_digits > limit.digits - limit.decimals {
            return Err(AmountProblem::TooLarge);
        }
        if is_ambiguous {
            return Err(AmountProblem::Ambiguous);
        }
        text.parse().map_err(|_| AmountProblem::NotANumber)
    }

    pub fn read_amount(self, typed: &str) -> Result<Decimal, AmountProblem> {
        self.read_number(typed, AMOUNT)
    }

    /// "December 2026".
    pub fn month_year(self, month: Date) -> String {
        let name = self.text(&format!("date.month.m{}", month.month()));
        format!("{name} {}", month.year())
    }

    /// The same at the start of a sentence: French writes months in lower case.
    pub fn month_title(self, month: Date) -> String {
        let text = self.month_year(month);
        let mut chars = text.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(chars).collect()
        })
    }

    /// `text` with the month inside. French writes "de" or "d'" before it, so the text has two
    /// versions: `<key>.vowel` and `<key>.other`.
    pub fn of_month(self, key: &str, month: impl Borrow<Date>) -> String {
        let month = *month.borrow();
        let name = self.month_year(month);
        let starts_with_vowel = matches!(month.month(), 4 | 8 | 10);
        let version = if starts_with_vowel { "vowel" } else { "other" };
        self.text_with(&format!("{key}.{version}"), &[("month", &name)])
    }

    /// "of Partner1" or "de Partner1". French elides it before a vowel: "d'Ana".
    pub fn of_name(self, name: &str) -> String {
        let is_vowel = |letter: char| {
            "a\u{e0}\u{e2}\u{e4}e\u{e9}\u{e8}\u{ea}\u{eb}i\u{ee}\u{ef}o\u{f4}\u{f6}u\u{f9}\u{fb}\u{fc}".contains(letter)
        };
        let first = name
            .chars()
            .next()
            .and_then(|letter| letter.to_lowercase().next());
        let key = if first.is_some_and(is_vowel) {
            "name.of.vowel"
        } else {
            "name.of.other"
        };
        self.text_with(key, &[("name", name)])
    }

    /// "29/12/2026" or "29 Dec 2026", which no English reader takes for another day.
    pub fn short_date(self, date: Date) -> String {
        match self {
            Self::En => format!("{} {} {}", date.day(), self.short_month(date), date.year()),
            Self::Fr => format!("{:02}/{:02}/{}", date.day(), date.month(), date.year()),
        }
    }

    /// "29/12/2026 23:15", at the time of the household.
    pub fn short_date_time(self, time: &ZonedDateTime) -> String {
        format!(
            "{} {}",
            self.short_date(time.date()),
            time.strftime("%H:%M")
        )
    }

    /// Title of a column: "Dec".
    pub fn short_month(self, month: Date) -> String {
        self.text(&format!("date.short_month.m{}", month.month()))
    }

    /// Text of `key.one` or `key.other`, where `%{count}` is the number.
    pub fn count(self, key: &str, count: usize) -> String {
        self.count_with(key, count, &[])
    }

    pub fn count_with(self, key: &str, count: usize, values: &[(&str, &str)]) -> String {
        let version = if count == 1 { "one" } else { "other" };
        let number = count.to_string();
        let mut all = vec![("count", number.as_str())];
        all.extend(values);
        self.text_with(&format!("{key}.{version}"), &all)
    }
}

const fn sign(value: Decimal) -> char {
    if value.is_sign_negative() && !value.is_zero() {
        MINUS
    } else {
        '+'
    }
}

fn shown_price(value: Decimal) -> Decimal {
    if value.is_zero() || value.abs() >= Decimal::ONE {
        return round(value, 2);
    }
    // Zeros between the decimal point and the first digit: 0.0123 has one.
    let digits = value.normalize().mantissa().unsigned_abs().ilog10() + 1;
    let zeros = value.normalize().scale().saturating_sub(digits);
    round(value, zeros + SMALL_PRICE_DIGITS)
}

/// Empty for an amount that rounds to zero.
fn minus(value: Decimal, decimals: u32) -> String {
    if round(value, decimals) < Decimal::ZERO {
        MINUS.to_string()
    } else {
        String::new()
    }
}

/// "1,234.56" but not "12,50": groups of three digits, then a point.
fn has_english_groups(text: &str) -> bool {
    let Some((whole, _)) = text.split_once('.') else {
        return false;
    };
    let mut groups = whole.strip_prefix('-').unwrap_or(whole).split(',');
    let first = groups.next().unwrap_or_default();
    (1..=3).contains(&first.len()) && groups.all(|group| group.len() == 3)
}

/// "1,234" or "12,345", but not "0,123": a comma that could be of thousands or of decimals.
fn has_one_english_group(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    unsigned.split_once(',').is_some_and(|(first, rest)| {
        (1..=3).contains(&first.len()) && !first.starts_with('0') && rest.len() == 3
    })
}

/// "12". None for anything else, such as "+12".
pub fn read_number(text: &str) -> Option<i64> {
    let is_number = (1..=18).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| text.parse().ok())?
}

/// "2026-12", the format of `<input type="month">`. An incomplete month is None.
pub fn read_month(text: &str) -> Option<Date> {
    let (year, month) = text.split_once('-')?;
    if year.len() != 4 || month.len() != 2 || !year.starts_with(['1', '2']) {
        return None;
    }
    Date::new(
        read_number(year)?.try_into().ok()?,
        read_number(month)?.try_into().ok()?,
        1,
    )
    .ok()
}

/// "2026-12-29", sent by the calendar of the browser, or "29/12/2026" typed without it.
pub fn read_date(text: &str) -> Option<Date> {
    let parts: Vec<&str> = text.split(['-', '/']).collect();
    let [first, month, last] = parts[..] else {
        return None;
    };
    let (year, day) = if text.contains('/') {
        (last, first)
    } else {
        (first, last)
    };
    Date::new(
        read_number(year)?.try_into().ok()?,
        read_number(month)?.try_into().ok()?,
        read_number(day)?.try_into().ok()?,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use rust_decimal::dec;

    fn plain(text: &str) -> String {
        text.replace(NO_BREAK_SPACE, " ").replace(MINUS, "-")
    }

    #[test]
    fn amounts_follow_the_language() {
        let (en, fr) = (Lang::En, Lang::Fr);
        assert_eq!(plain(&fr.money(dec!(1234.56))), "1 234,56 \u{20ac}");
        assert_eq!(plain(&fr.money(dec!(-1234567.5))), "-1 234 567,50 \u{20ac}");
        assert_eq!(plain(&en.money(dec!(-1234.5))), "-\u{20ac}1,234.50");
        assert_eq!(plain(&en.signed_money(dec!(257))), "+\u{20ac}257.00");
        assert_eq!(plain(&fr.signed_money(dec!(-257))), "-257,00 \u{20ac}");
        assert_eq!(plain(&fr.number(dec!(100))), "100,00");
        assert_eq!(plain(&fr.number(dec!(-0.001))), "0,00");
        assert_eq!(plain(&fr.percentage(Some(dec!(23.45)))), "23,5 %");
        assert_eq!(en.percentage(Some(dec!(23.4))), "23.4%");
        assert_eq!(fr.percentage(None), "\u{2014}");
        assert_eq!(fr.typed_amount(dec!(-1257)), "-1257,00");
    }

    #[test]
    fn the_year_page_drops_the_cents_from_100_on() {
        let short = |value| plain(&Lang::Fr.short_number(value));
        assert_eq!(short(dec!(99.99)), "99,99");
        assert_eq!(short(dec!(100)), "100");
        assert_eq!(short(dec!(-257.50)), "-258");
        assert_eq!(short(dec!(1234.49)), "1 234");
        let exact = |value| plain(&Lang::Fr.exact_amount(value));
        assert_eq!(exact(Some(dec!(99.99))), "");
        assert_eq!(exact(Some(dec!(-257.50))), "-257,50 \u{20ac}");
        assert_eq!(exact(None), "");
    }

    #[test]
    fn typed_amounts_are_read_or_refused() {
        use AmountProblem::*;
        for lang in Lang::ALL {
            for (typed, expected) in [
                ("12,50", Ok(dec!(12.50))),
                ("12.5", Ok(dec!(12.5))),
                ("1 234,56", Ok(dec!(1234.56))),
                ("1\u{202f}234,56", Ok(dec!(1234.56))),
                ("\u{2212}257", Ok(dec!(-257))),
                ("000000000000012", Ok(dec!(12))),
                ("999999999999.99", Ok(dec!(999999999999.99))),
                ("", Err(Missing)),
                ("1e3", Err(NotANumber)),
                ("--1", Err(NotANumber)),
                (".5", Err(NotANumber)),
                ("5,", Err(NotANumber)),
                ("\u{b2}", Err(NotANumber)),
                ("12.345", Err(TooManyDecimals)),
                ("1,234", Err(TooManyDecimals)),
                ("1234567890123", Err(TooLarge)),
                ("1234567890123,45", Err(TooManyDigits)),
            ] {
                assert_eq!(lang.read_amount(typed), expected, "{lang:?} {typed}");
            }
            assert_eq!(lang.read_amount(&"9".repeat(500_000)), Err(TooManyDigits));
        }
        assert_eq!(Lang::En.read_amount("1,234.56"), Ok(dec!(1234.56)));
        assert_eq!(Lang::En.read_amount("12,34.56"), Err(NotANumber));
        assert_eq!(Lang::Fr.read_amount("1,234.56"), Err(NotANumber));
    }

    #[test]
    fn prices_and_quantities_have_no_useless_zero() {
        let price = |value| plain(&Lang::Fr.price(value));
        for (value, text) in [
            (dec!(693.260000), "693,26"),
            (dec!(84123.456789), "84 123,46"),
            (dec!(0.123456), "0,123456"),
            (dec!(0.012345678), "0,0123457"),
            (dec!(0.000123), "0,000123"),
            (dec!(0.500000), "0,50"),
            (dec!(0.9999999), "1,00"),
            (dec!(0), "0,00"),
        ] {
            assert_eq!(price(value), text);
        }
        assert_eq!(plain(&Lang::Fr.exact_price(dec!(98.765432))), "98,765432");
        assert_eq!(plain(&Lang::Fr.exact_price(dec!(85000))), "85 000,00");
        assert_eq!(plain(&Lang::Fr.quantity(dec!(12.50000000))), "12,5");
        assert_eq!(plain(&Lang::En.quantity(dec!(1200))), "1,200");
        assert_eq!(Lang::En.typed_quantity(dec!(1200)), "1200");
        assert_eq!(plain(&Lang::Fr.typed_price(dec!(-7900))), "-7 900,00");
    }

    #[test]
    fn other_currencies_show_their_code() {
        let (en, fr) = (Lang::En, Lang::Fr);
        assert_eq!(plain(&fr.money_in(dec!(-1500), "USD")), "-1 500,00 USD");
        assert_eq!(plain(&en.money_in(dec!(1500), "EUR")), "\u{20ac}1,500.00");
        assert_eq!(plain(&fr.signed_money_in(dec!(-12.3), "USD")), "-12,30 USD");
        assert_eq!(
            plain(&fr.price_in(dec!(0.000123), "EUR")),
            "0,000123 \u{20ac}"
        );
        assert_eq!(plain(&fr.signed_price_in(dec!(-5.5), "USD")), "-5,50 USD");
        assert_eq!(plain(&fr.signed_percentage(Some(dec!(15.65)))), "+15,7 %");
        assert_eq!(fr.signed_percentage(None), "\u{2014}");
    }

    #[test]
    fn a_comma_that_can_be_read_two_ways_is_refused() {
        let read = |lang: Lang, typed| lang.read_number(typed, QUANTITY);
        assert_eq!(read(Lang::En, "1,234"), Err(AmountProblem::Ambiguous));
        assert_eq!(read(Lang::En, "-12,345"), Err(AmountProblem::Ambiguous));
        assert_eq!(read(Lang::En, "0,123"), Ok(dec!(0.123)));
        assert_eq!(read(Lang::En, "1,2345"), Ok(dec!(1.2345)));
        assert_eq!(read(Lang::En, "1.234"), Ok(dec!(1.234)));
        assert_eq!(read(Lang::Fr, "1,234"), Ok(dec!(1.234)));
        assert_eq!(
            read(Lang::Fr, "1,234567891"),
            Err(AmountProblem::TooManyDecimals)
        );
    }

    #[test]
    fn dates_follow_the_language() {
        let day = date(2026, 8, 5);
        assert_eq!(Lang::Fr.short_date(day), "05/08/2026");
        assert_eq!(Lang::En.short_date(day), "5 Aug 2026");
        assert_eq!(Lang::Fr.month_title(day), "Ao\u{fb}t 2026");
        assert_eq!(Lang::En.month_year(day), "August 2026");
    }

    #[test]
    fn only_complete_months_are_read() {
        assert_eq!(read_month("2026-12"), Some(date(2026, 12, 1)));
        for text in [
            "",
            "2026",
            "2026-1",
            "2026-13",
            "2026-00",
            "0026-12",
            "3026-12",
            "2026-12-01",
            "2026-1\u{b2}",
            "+026-12",
        ] {
            assert_eq!(read_month(text), None, "{text}");
        }
    }

    #[test]
    fn dates_come_from_a_calendar_or_from_the_keyboard() {
        let day = Some(date(2026, 2, 28));
        assert_eq!(read_date("2026-02-28"), day);
        assert_eq!(read_date("28/02/2026"), day);
        for text in ["2026-02-30", "28/02", "a/b/c", "", "28/02/2026/1"] {
            assert_eq!(read_date(text), None, "{text}");
        }
    }
}
