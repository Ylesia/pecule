//! Languages of the interface. The texts are in `locales/`.

use jiff::civil::Date;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Fr,
}

impl Lang {
    pub const ALL: [Self; 2] = [Self::En, Self::Fr];

    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Fr => "fr",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|lang| lang.code() == code)
    }

    /// Name of the language in that language, for the lists where one is chosen.
    pub fn own_name(self) -> String {
        self.text("language.own_name")
    }

    /// First known language of an `Accept-Language` header. Used only before the first setup.
    pub fn from_accept_language(header: &str) -> Option<Self> {
        header
            .split(',')
            .filter_map(|entry| entry.split([';', '-']).next())
            .find_map(|code| Self::from_code(&code.trim().to_ascii_lowercase()))
    }

    pub fn text(self, key: &str) -> String {
        crate::_rust_i18n_translate(self.code(), key).into_owned()
    }

    /// Text of `key` where each `%{name}` is replaced by its value.
    pub fn text_with(self, key: &str, values: &[(&str, &str)]) -> String {
        let text = self.text(key);
        let mut rest = text.as_str();
        let mut out = String::with_capacity(text.len());
        // One pass: a value that itself contains "%{...}" is left as it is.
        while let Some(start) = rest.find("%{") {
            let Some(length) = rest[start..].find('}') else {
                break;
            };
            let name = &rest[start + 2..start + length];
            out.push_str(&rest[..start]);
            match values.iter().find(|(key, _)| *key == name) {
                Some((_, value)) => out.push_str(value),
                None => out.push_str(&rest[start..=start + length]),
            }
            rest = &rest[start + length + 1..];
        }
        out.push_str(rest);
        out
    }

    /// For example "Tuesday 29 December 2026".
    pub fn long_date(self, date: Date) -> String {
        let weekday = self.text(&format!(
            "date.weekday.d{}",
            date.weekday().to_monday_one_offset()
        ));
        let month = self.text(&format!("date.month.m{}", date.month()));
        self.text_with(
            "date.long",
            &[
                ("weekday", &weekday),
                ("day", &date.day().to_string()),
                ("month", &month),
                ("year", &date.year().to_string()),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_in_each_language() {
        let date = jiff::civil::date(2026, 12, 29);
        assert_eq!(Lang::En.long_date(date), "Tuesday 29 December 2026");
        assert_eq!(Lang::Fr.long_date(date), "mardi 29 d\u{e9}cembre 2026");
    }

    #[test]
    fn a_value_is_not_read_as_a_pattern() {
        let text = Lang::En.text_with("home.hello", &[("name", "%{name}")]);
        assert_eq!(text, "Hello %{name}");
    }

    #[test]
    fn the_browser_language_is_recognised() {
        let read = Lang::from_accept_language;
        assert_eq!(read("fr-CH, fr;q=0.9, en;q=0.8"), Some(Lang::Fr));
        assert_eq!(read("de, en;q=0.5"), Some(Lang::En));
        assert_eq!(read("de"), None);
    }
}
