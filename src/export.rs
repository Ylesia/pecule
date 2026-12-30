//! The complete export: a ZIP archive with all the data in one JSON file, and tables to open in
//! a spreadsheet. It holds the data of the modules that are off too: they are still there.

use std::io::{Cursor, Write};

use jiff::{ZonedDateTime, civil::Date};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection, PgPool};
use zip::{ZipWriter, write::SimpleFileOptions};

use crate::{
    db::admin::export::{Sheet, TABLES, Table, Value, json_rows},
    i18n::Lang,
};

/// To raise when the JSON file changes in a way that a program reading it must know.
const FORMAT_VERSION: u8 = 1;
const JSON_FILE: &str = "pecule.json";
/// Excel reads a file as UTF-8 only when it starts with this mark.
const BYTE_ORDER_MARK: &str = "\u{feff}";

pub fn file_name(day: Date) -> String {
    format!("pecule-export-{day}.zip")
}

pub fn sheet_file(lang: Lang, sheet: Sheet) -> String {
    format!(
        "{}.csv",
        lang.text(&format!("export.file.{}", sheet.code()))
    )
}

pub fn read_me_file(lang: Lang) -> String {
    lang.text("export.file.read_me")
}

pub const fn json_file() -> &'static str {
    JSON_FILE
}

/// The whole archive. Every file shows the same instant, whatever is typed meanwhile.
pub async fn build(db: &PgPool, lang: Lang, now: &ZonedDateTime) -> anyhow::Result<Vec<u8>> {
    let mut connection = db.acquire().await?;
    let mut tx = connection
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    archive.start_file(read_me_file(lang), options)?;
    archive.write_all(read_me(lang, now).as_bytes())?;
    archive.start_file(JSON_FILE, options)?;
    write_json(&mut tx, &mut archive, now).await?;
    for sheet in Sheet::ALL {
        let table = sheet.read(&mut tx).await?;
        archive.start_file(sheet_file(lang, sheet), options)?;
        archive.write_all(csv(&table, lang, now).as_bytes())?;
    }
    tx.commit().await?;
    Ok(archive.finish()?.into_inner())
}

async fn write_json(
    db: &mut PgConnection,
    out: &mut impl Write,
    now: &ZonedDateTime,
) -> anyhow::Result<()> {
    write!(
        out,
        "{{\"format\":\"pecule-export\",\"version\":{FORMAT_VERSION},\
         \"program_version\":\"{}\",\"exported_at\":\"{}\",\"tables\":{{",
        env!("CARGO_PKG_VERSION"),
        now.timestamp(),
    )?;
    for (index, table) in TABLES.iter().enumerate() {
        let separator = if index == 0 { "" } else { "," };
        write!(out, "{separator}\n\"{}\":[", table.0)?;
        let mut is_first = true;
        json_rows(db, *table, |row| {
            let separator = if is_first { "" } else { "," };
            is_first = false;
            write!(out, "{separator}\n{row}")
        })
        .await?;
        write!(out, "]")?;
    }
    writeln!(out, "}}}}")?;
    Ok(())
}

fn read_me(lang: Lang, now: &ZonedDateTime) -> String {
    let files: Vec<_> = Sheet::ALL
        .iter()
        .map(|sheet| format!("- {}", sheet_file(lang, *sheet)))
        .collect();
    let values = [
        ("date", lang.short_date_time(now)),
        ("json", JSON_FILE.to_owned()),
        ("files", files.join("\n")),
    ];
    let values = values
        .each_ref()
        .map(|(name, value)| (*name, value.as_str()));
    // As Windows reads it.
    lang.text_with("export.read_me", &values)
        .replace('\n', "\r\n")
}

fn csv(table: &Table, lang: Lang, now: &ZonedDateTime) -> String {
    let separator = match lang {
        Lang::En => ",",
        Lang::Fr => ";",
    };
    let mut out = BYTE_ORDER_MARK.to_owned();
    let titles = table.columns.iter();
    let titles = titles.map(|name| lang.text(&format!("export.column.{name}")));
    let mut line = |cells: Vec<String>| {
        let cells: Vec<_> = cells.iter().map(|cell| quoted(cell, separator)).collect();
        out.push_str(&cells.join(separator));
        out.push_str("\r\n");
    };
    line(titles.collect());
    for row in &table.rows {
        line(row.iter().map(|value| cell(value, lang, now)).collect());
    }
    out
}

fn quoted(cell: &str, separator: &str) -> String {
    if cell.contains(['"', '\r', '\n']) || cell.contains(separator) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_owned()
    }
}

fn cell(value: &Value, lang: Lang, now: &ZonedDateTime) -> String {
    match value {
        Value::Text(text) => harmless(text),
        Value::Key(key) => lang.text(key),
        Value::Member(Some(name)) => harmless(name),
        Value::Member(None) => lang.text("member.shared"),
        Value::Number(number) => plain_number(*number, lang),
        Value::Whole(number) => number.to_string(),
        Value::Flag(true) => lang.text("admin.choice.yes").to_lowercase(),
        Value::Flag(false) => lang.text("admin.choice.no").to_lowercase(),
        Value::Month(month) => match lang {
            Lang::En => month.strftime("%Y-%m").to_string(),
            Lang::Fr => month.strftime("%m/%Y").to_string(),
        },
        Value::Date(date) => plain_date(*date, lang),
        Value::Time(time) => {
            let time = time.to_zoned_datetime(now.time_zone().clone());
            format!(
                "{} {}",
                plain_date(time.date(), lang),
                time.strftime("%H:%M")
            )
        }
        Value::Empty => String::new(),
    }
}

/// A spreadsheet runs a text that starts with one of these as a formula. The apostrophe tells it
/// not to.
fn harmless(text: &str) -> String {
    if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

/// No separator between the thousands: a spreadsheet would read a text.
fn plain_number(number: Decimal, lang: Lang) -> String {
    match lang {
        Lang::En => number.to_string(),
        Lang::Fr => number.to_string().replace('.', ","),
    }
}

fn plain_date(date: Date, lang: Lang) -> String {
    match lang {
        Lang::En => date.to_string(),
        Lang::Fr => date.strftime("%d/%m/%Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use super::*;

    fn table() -> Table {
        Table {
            columns: &["name", "amount"],
            rows: vec![
                vec![
                    Value::Text("=1+1".to_owned()),
                    Value::Number(dec!(-1234.50)),
                ],
                vec![Value::Text("a \"b\"; c, d".to_owned()), Value::Empty],
            ],
        }
    }

    fn written(lang: Lang) -> String {
        let now = "2026-12-29T10:00:00[Europe/Paris]".parse().unwrap();
        csv(&table(), lang, &now)
    }

    #[test]
    fn a_text_is_never_a_formula_and_a_number_stays_a_number() {
        assert_eq!(
            written(Lang::Fr),
            "\u{feff}Nom;Montant\r\n'=1+1;-1234,50\r\n\"a \"\"b\"\"; c, d\";\r\n"
        );
        assert_eq!(
            written(Lang::En),
            "\u{feff}Name,Amount\r\n'=1+1,-1234.50\r\n\"a \"\"b\"\"; c, d\",\r\n"
        );
    }
}
