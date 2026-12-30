#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The complete export: nothing is missing, nothing secret is inside.

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};

use axum::http::StatusCode;
use common::{ALL_ON, PASSWORD_1, Site};
use pecule::{
    db::{self, admin::export::TABLES},
    i18n::Lang,
    modules::ModuleSwitches,
};
use serde_json::Value;
use sqlx::PgPool;

fn unzip(archive: &[u8]) -> BTreeMap<String, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut file = archive.by_index(index).unwrap();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            (file.name().unwrap().into_owned(), text)
        })
        .collect()
}

/// Everything in the database is in the export, or left out on purpose.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn every_table_is_exported_or_left_out_on_purpose(db: PgPool) {
    let left_out = [
        "_sqlx_migrations",
        // Accounts and passwords, and who logged in or changed what.
        "users",
        "sessions",
        "two_factor",
        "recovery_codes",
        "login_attempts",
        // The access of the agents, and what they asked.
        "agent_tokens",
        "agent_calls",
        "agent_proposals",
        "login_log",
        "admin_changes",
    ];
    let known: BTreeSet<_> = TABLES
        .iter()
        .map(|(table, _)| *table)
        .chain(left_out)
        .collect();
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT tablename::text FROM pg_tables WHERE schemaname = 'public'")
            .fetch_all(&db)
            .await
            .unwrap();
    let tables: BTreeSet<_> = tables.iter().map(String::as_str).collect();
    assert_eq!(tables, known);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_archive_holds_the_data_in_the_language_of_the_household(db: PgPool) {
    let site = Site::ready(db).await;
    assert!(db::wealth::demo::add(&site.db).await.unwrap());
    let id = site.entry("Groceries@Shared", "2026-12", "-1234.5").await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "UPDATE budget_entries SET note = '=HYPERLINK(\"x\";1)' WHERE id = {id};
         INSERT INTO logos (hash, content) VALUES (repeat('a', 64), decode(repeat('ff', 100), 'hex'));
         INSERT INTO scenarios (module, name, inputs)
             VALUES ('rental', 'Flat', '{{\"year\": \"2027\"}}'), ('loan', 'House', '{{}}');"
    )))
    .execute(&site.db)
    .await
    .unwrap();
    // The data of a module that is off is still the data of the household.
    let no_rental = ModuleSwitches {
        rental: false,
        ..ALL_ON
    };
    let mut admin = site.logged_in(1).await;
    for (lang, entries, line, scenarios, scenario) in [
        (
            Lang::Fr,
            "budget_lignes.csv",
            ";Commun;-1234,50;R\u{e9}elle;Saisie;\"'=HYPERLINK(\"\"x\"\";1)\";",
            "locatif_scenarios.csv",
            "Flat;2027;;",
        ),
        (
            Lang::En,
            "budget_entries.csv",
            ",Shared,-1234.50,Actual,Typed,\"'=HYPERLINK(\"\"x\"\";1)\",",
            "rental_scenarios.csv",
            "Flat,2027,,",
        ),
    ] {
        db::settings::save(&site.db, lang, no_rental).await.unwrap();
        let answer = admin.post("/export", &[]).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.headers["cache-control"], "no-store");
        let name = answer.headers["content-disposition"]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(
            name.starts_with("attachment; filename=\"pecule-export-20"),
            "{name}"
        );
        let files = unzip(&answer.bytes);
        assert_eq!(files.len(), 14, "{:?}", files.keys());
        assert!(files[entries].contains(line), "{}", files[entries]);
        assert!(files[scenarios].contains(scenario), "{}", files[scenarios]);
        for (name, text) in &files {
            // A column without a title would show the name of its text.
            assert!(
                !text.contains("export.") && !text.contains("budget."),
                "{name}: {text}"
            );
            assert!(
                !text.contains("argon2") && !text.contains(PASSWORD_1),
                "{name}"
            );
        }
        let json: Value = serde_json::from_str(&files["pecule.json"]).unwrap();
        assert_eq!(json["format"], "pecule-export");
        let tables = json["tables"].as_object().unwrap();
        assert_eq!(tables.len(), TABLES.len());
        for (table, rows) in tables {
            let count = site.number(&format!("SELECT count(*) FROM {table}")).await;
            assert_eq!(
                i64::try_from(rows.as_array().unwrap().len()).unwrap(),
                count,
                "{table}"
            );
        }
        assert_eq!(tables["logos"][0]["content"], "/".repeat(133) + "w==");
    }
    assert_eq!(
        site.number("SELECT count(*) FROM admin_changes WHERE action = 'exported'")
            .await,
        2
    );
}
