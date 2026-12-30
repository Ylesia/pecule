//! Reference exchange rates of the European Central Bank: an official file, published each working
//! day around 16:00. "1 EUR = x units of the currency."

use std::str::FromStr;

use jiff::civil::Date;
use rust_decimal::Decimal;

use super::{Http, Problem};

const URL: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rate {
    pub currency: String,
    pub date: Date,
    pub rate: Decimal,
}

pub fn latest(http: &dyn Http) -> Result<Vec<Rate>, Problem> {
    let reply = http.get(URL, &[("accept", "application/xml")])?;
    if reply.status != 200 {
        return Err(Problem::Refused {
            status: reply.status,
            message: String::new(),
        });
    }
    let text = String::from_utf8(reply.body).map_err(|_| Problem::Unreadable)?;
    let rates = read(&text);
    if rates.is_empty() {
        return Err(Problem::Unreadable);
    }
    Ok(rates)
}

/// The file holds one flat list of `<Cube>` elements: the day in one, then a currency in each.
/// Their attributes are all that is needed, so there is no XML library.
fn read(text: &str) -> Vec<Rate> {
    let mut date = None;
    let mut rates = Vec::new();
    for element in text.split("<Cube").skip(1) {
        let element = element.split('>').next().unwrap_or_default();
        if let Some(time) = attribute(element, "time") {
            date = Date::from_str(time).ok();
        }
        let found = attribute(element, "currency")
            .filter(|code| code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()))
            .zip(attribute(element, "rate"))
            .and_then(|(currency, rate)| Some((currency, Decimal::from_str(rate).ok()?)))
            .filter(|(_, rate)| *rate > Decimal::ZERO)
            .zip(date);
        if let Some(((currency, rate), date)) = found {
            rates.push(Rate {
                currency: currency.to_owned(),
                date,
                rate,
            });
        }
    }
    rates
}

fn attribute<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let (_, after) = element.split_once(&format!(" {name}="))?;
    let quote = after.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    after[1..].split(quote).next()
}
