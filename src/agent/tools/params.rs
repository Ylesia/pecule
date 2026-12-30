//! Reads the parameters sent by an agent. A wrong value gives the possible ones.

use jiff::civil::Date;
use serde_json::{Map, Value};
use sqlx::PgPool;

use super::ToolError;
use crate::{
    db::members::{self, Member},
    domain::wealth::history::Period,
    format::{read_month, read_number},
    modules::Module,
};

/// The household as a whole.
pub const ALL: &str = "all";
/// The member that stands for what the partners share.
const SHARED: &str = "shared";
const SEARCH_CHARS: usize = 100;

pub struct Arguments(pub Map<String, Value>);

fn wrong(name: &str, expected: &str) -> ToolError {
    ToolError::Refused(format!("{name} is not valid. Expected: {expected}."))
}

/// How the agents call a member.
pub fn member_code(name: Option<&str>) -> String {
    name.map_or_else(|| SHARED.to_owned(), str::to_lowercase)
}

/// One member, or nobody in particular.
pub struct Chosen(pub Option<Member>);

impl Chosen {
    pub fn id(&self) -> Option<i64> {
        self.0.as_ref().map(|member| member.id)
    }

    pub fn code(&self) -> String {
        match &self.0 {
            Some(member) => member_code(member.name.as_deref()),
            None => ALL.to_owned(),
        }
    }
}

impl Arguments {
    /// An agent can send 2026 or "2026". Missing, empty or null: the default.
    fn text(&self, name: &str) -> Result<String, ToolError> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(text)) => Ok(text.trim().to_owned()),
            Some(Value::Number(number)) if !number.is_f64() => Ok(number.to_string()),
            Some(_) => Err(wrong(name, "a text")),
        }
    }

    /// A short text of any kind.
    pub fn search(&self, name: &str) -> Result<String, ToolError> {
        let text = self.text(name)?;
        if text.chars().count() > SEARCH_CHARS || text.chars().any(char::is_control) {
            return Err(wrong(name, "a text of 100 characters at most"));
        }
        Ok(text)
    }

    pub fn long_text(&self, name: &str, max: usize) -> Result<String, ToolError> {
        let text = self.text(name)?.replace("\r\n", "\n");
        let is_forbidden = |c: char| c.is_control() && !['\n', '\t'].contains(&c);
        if text.chars().count() > max || text.chars().any(is_forbidden) {
            return Err(wrong(name, &format!("a text of {max} characters at most")));
        }
        Ok(text)
    }

    /// One of `possible`, or nothing.
    pub fn code<T: Copy>(
        &self,
        name: &str,
        possible: &[T],
        code: impl Fn(T) -> &'static str,
    ) -> Result<Option<T>, ToolError> {
        let text = self.text(name)?.to_lowercase();
        if text.is_empty() {
            return Ok(None);
        }
        let mut values = possible.iter().copied();
        if let Some(value) = values.find(|value| code(*value) == text) {
            return Ok(Some(value));
        }
        let codes: Vec<_> = possible.iter().map(|value| code(*value)).collect();
        Err(wrong(name, &one_of(&codes)))
    }

    pub async fn member(&self, db: &PgPool) -> Result<Chosen, ToolError> {
        let wanted = self.text("member")?.to_lowercase();
        if wanted.is_empty() || wanted == ALL {
            return Ok(Chosen(None));
        }
        let members = members::all(db).await?;
        let mut codes: Vec<_> = members
            .iter()
            .map(|member| member_code(member.name.as_deref()))
            .collect();
        if let Some(place) = codes.iter().position(|code| *code == wanted) {
            return Ok(Chosen(members.into_iter().nth(place)));
        }
        codes.push(ALL.to_owned());
        Err(wrong("member", &one_of(&codes)))
    }

    /// First day of the month.
    pub fn month(&self, today: Date) -> Result<Date, ToolError> {
        let text = self.text("month")?;
        if text.is_empty() {
            return Ok(today.first_of_month());
        }
        read_month(&text).ok_or_else(|| wrong("month", "YYYY-MM, for example 2026-12"))
    }

    pub fn year(&self, today: Date) -> Result<i16, ToolError> {
        let text = self.text("year")?;
        if text.is_empty() {
            return Ok(today.year());
        }
        as_year(&text).ok_or_else(|| wrong("year", "YYYY, for example 2026"))
    }

    pub fn period(&self) -> Result<Period, ToolError> {
        let period = self.code("period", &Period::ALL, Period::code)?;
        Ok(period.unwrap_or_default())
    }

    /// A simulator that is not switched off.
    pub fn module(&self, enabled: &[Module]) -> Result<Option<Module>, ToolError> {
        self.code("module", enabled, Module::code)
    }

    pub fn page(&self) -> Result<i64, ToolError> {
        let text = self.text("page")?;
        if text.is_empty() {
            return Ok(1);
        }
        let page = read_number(&text).filter(|page| *page >= 1);
        page.ok_or_else(|| wrong("page", "a number, from 1"))
    }

    pub fn optional_number(&self, name: &str) -> Result<Option<i64>, ToolError> {
        let text = self.text(name)?;
        if text.is_empty() {
            return Ok(None);
        }
        let number = read_number(&text).ok_or_else(|| wrong(name, "a number"))?;
        Ok(Some(number))
    }

    /// `source`: where the agent finds the number.
    pub fn number(&self, name: &str, source: &str) -> Result<i64, ToolError> {
        let expected = || wrong(name, &format!("a number, given by the tool {source}"));
        self.optional_number(name)?.ok_or_else(expected)
    }

    pub fn flag(&self, name: &str) -> Result<bool, ToolError> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(false),
            Some(Value::Bool(is_on)) => Ok(*is_on),
            Some(_) => Err(wrong(name, "true or false")),
        }
    }

    pub fn object(&self, name: &str) -> Result<Map<String, Value>, ToolError> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(Map::new()),
            Some(Value::Object(values)) => Ok(values.clone()),
            Some(_) => Err(wrong(name, "an object, {field: value}")),
        }
    }
}

pub fn one_of<S: AsRef<str>>(codes: &[S]) -> String {
    let codes: Vec<_> = codes.iter().map(AsRef::as_ref).collect();
    format!("one of {}", codes.join(", "))
}

/// "2026".
pub fn as_year(text: &str) -> Option<i16> {
    let year = read_number(text).filter(|year| (1000..=2999).contains(year))?;
    year.try_into().ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use serde_json::json;

    use super::*;

    fn sent(value: Value) -> Arguments {
        match value {
            Value::Object(values) => Arguments(values),
            _ => panic!("not an object"),
        }
    }

    fn message<T>(result: Result<T, ToolError>) -> String {
        match result {
            Err(ToolError::Refused(message)) => message,
            _ => panic!("accepted"),
        }
    }

    #[test]
    fn an_empty_value_is_the_default() {
        let today = date(2026, 12, 29);
        for value in [
            json!({}),
            json!({"month": null, "year": ""}),
            json!({"year": " "}),
        ] {
            let arguments = sent(value);
            assert_eq!(arguments.month(today).ok(), Some(date(2026, 12, 1)));
            assert_eq!(arguments.year(today).ok(), Some(2026));
            assert_eq!(arguments.page().ok(), Some(1));
            assert_eq!(arguments.period().ok(), Some(Period::Month));
        }
        let arguments = sent(json!({"month": "2025-02", "year": 2024, "page": "3"}));
        assert_eq!(arguments.month(today).ok(), Some(date(2025, 2, 1)));
        assert_eq!(arguments.year(today).ok(), Some(2024));
        assert_eq!(arguments.page().ok(), Some(3));
    }

    #[test]
    fn a_wrong_value_gives_the_possible_ones() {
        let today = date(2026, 12, 29);
        for month in [
            json!("2026-13"),
            json!("12/2026"),
            json!(true),
            json!(["2026-12"]),
        ] {
            assert!(sent(json!({ "month": month })).month(today).is_err());
        }
        for year in [json!("26"), json!(2026.5), json!("3000"), json!(-1)] {
            assert!(sent(json!({ "year": year })).year(today).is_err());
        }
        for page in [json!(0), json!("-1"), json!("one")] {
            assert!(sent(json!({ "page": page })).page().is_err());
        }
        let period = message(sent(json!({"period": "7j"})).period());
        assert_eq!(
            period,
            "period is not valid. Expected: one of 7d, 1m, 3m, 1y, ytd, all."
        );
        let module = sent(json!({"module": "rental"})).module(&[Module::Loan]);
        assert_eq!(
            message(module),
            "module is not valid. Expected: one of loan."
        );
        assert!(sent(json!({"search": "a\u{0}b"})).search("search").is_err());
        assert!(
            sent(json!({"search": "a".repeat(101)}))
                .search("search")
                .is_err()
        );
        assert!(sent(json!({"confirm": "true"})).flag("confirm").is_err());
        assert!(sent(json!({"values": "a"})).object("values").is_err());
    }
}
