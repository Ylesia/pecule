#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Every address and every form of the application, with values that no page would send. The
//! answer may be a refusal, never a failure. The forms are read in the pages: a new one is covered
//! on the day it is added.

mod common;

use std::collections::BTreeSet;

use axum::http::Method;
use common::{Browser, Site, encode};
use pecule::{db, web};
use sqlx::PgPool;

const VALUES: &[&str] = &[
    "",
    "-1",
    "0.0000000000000000000000000001",
    "99999999999999999999999999999999",
    "1e309",
    "NaN",
    "9999-12-31",
    "0000-00",
    "\0",
    "';DROP TABLE users;--",
    "\u{ff19}\u{202e}\u{1f4a3}",
];
/// Addresses that end or change something that the next ones need.
const LATER: &[&str] = &["delete", "logout", "reset", "/agent-proposals"];

struct Form {
    is_post: bool,
    action: String,
    fields: Vec<(String, String)>,
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let value = tag[start..].split('"').next()?;
    let clear = [
        ("&#34;", "\""),
        ("&#39;", "'"),
        ("&#60;", "<"),
        ("&#62;", ">"),
        ("&#38;", "&"),
    ];
    Some(
        clear
            .iter()
            .fold(value.to_owned(), |text, (from, to)| text.replace(from, to)),
    )
}

/// The forms of a page, filled as the browser would send them. A field can be outside its form,
/// even before it: it then names the form.
fn forms(page: &str) -> Vec<Form> {
    enum Owner {
        Place(usize),
        Named(String),
    }
    let mut found: Vec<(String, Form)> = Vec::new();
    let mut fields: Vec<(Owner, String, String)> = Vec::new();
    let mut inside = None;
    // The options that come next give the value of the last field.
    let mut in_list = false;
    for tag in page.split('<').skip(1) {
        let head = format!(" {}", tag.split('>').next().unwrap());
        let kind = head.split_whitespace().next().unwrap_or_default();
        let named = |name: &str| attribute(&head, name);
        match kind {
            "form" => {
                let form = Form {
                    is_post: named("method").as_deref() == Some("post"),
                    action: named("action").unwrap_or_default(),
                    fields: Vec::new(),
                };
                found.push((named("id").unwrap_or_default(), form));
                inside = Some(found.len() - 1);
            }
            "/form" => inside = None,
            "input" | "textarea" | "select" => {
                let owner = named("form").map(Owner::Named);
                let owner = owner.or(inside.map(Owner::Place));
                let is_box =
                    ["checkbox", "radio"].contains(&named("type").unwrap_or_default().as_str());
                in_list = kind == "select";
                if let (Some(owner), Some(name)) = (owner, named("name"))
                    && (!is_box || head.contains(" checked"))
                {
                    let default = if is_box { "on" } else { "" };
                    fields.push((owner, name, named("value").unwrap_or(default.to_owned())));
                } else {
                    in_list = false;
                }
            }
            "option" if in_list => {
                if let Some((_, _, value)) = fields.last_mut()
                    && (value.is_empty() || head.contains(" selected"))
                {
                    *value = named("value").unwrap_or_default();
                }
            }
            _ => {}
        }
    }
    for (owner, name, value) in fields {
        let place = match owner {
            Owner::Place(place) => Some(place),
            Owner::Named(id) => found.iter().position(|(own, _)| *own == id),
        };
        if let Some(place) = place {
            found[place].1.fields.push((name, value));
        }
    }
    let forms = found.into_iter().map(|(_, form)| form);
    forms.filter(|form| form.is_post).collect()
}

/// A household with one object of each kind, so that the pages of an object exist.
async fn furnished(db: PgPool) -> (Site, Browser) {
    let site = Site::ready(db).await;
    db::wealth::demo::add(&site.db).await.unwrap();
    site.entry("Groceries", "2026-12", "50").await;
    site.recurring("Groceries", "2026-01", "monthly", "50")
        .await;
    site.subscription("Invented", "2026-01", 5, "monthly", "9.99")
        .await;
    let mut admin = site.logged_in(1).await;
    for path in ["/rental", "/income-tax", "/loan"] {
        let page = admin.get(path).await.body;
        // The example of the page, saved as it is.
        let form = forms(&page)
            .into_iter()
            .max_by_key(|form| form.fields.len())
            .unwrap();
        let mut fields = form.fields;
        fields.push(("name".to_owned(), "Example".to_owned()));
        let fields: Vec<_> = fields
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        let answer = admin
            .post_raw(&format!("{path}/scenarios/new"), &fields)
            .await;
        assert_eq!(answer.status.as_u16(), 303, "{path}: {}", answer.body);
    }
    (site, admin)
}

async fn ids(site: &Site) -> Vec<String> {
    let sql = "SELECT DISTINCT id FROM (SELECT id FROM accounts UNION SELECT id FROM assets
               UNION SELECT id FROM scenarios UNION SELECT id FROM users) ids ORDER BY id LIMIT 4";
    let ids: Vec<i64> = sqlx::query_scalar(sql).fetch_all(&site.db).await.unwrap();
    ids.iter().map(ToString::to_string).collect()
}

fn with_parameter(path: &str, value: &str) -> String {
    let parts = path.split('/');
    let filled = parts.map(|part| if part.starts_with('{') { value } else { part });
    filled.collect::<Vec<_>>().join("/")
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn no_address_breaks_the_server(db: PgPool) {
    let (_site, mut admin) = furnished(db).await;
    let token = admin.token("/admin").await;
    let mut sent = 0;
    let odd = [
        "0",
        "-1",
        "99999999999999999999",
        "9999-12",
        "0000-00",
        "%00",
        "%FF",
        "a%2Fb",
        "'%20OR%201=1--",
        "%F0%9F%92%A3",
    ];
    let queries: Vec<String> = [
        "month",
        "year",
        "period",
        "page",
        "scenario",
        "member",
        "hidden",
        "axis",
        "return_month",
        "q",
        "source",
        "category",
        "outcome",
        "status",
        "next",
        "lang",
        "view",
    ]
    .iter()
    .flat_map(|name| {
        // One value out of three is enough here: the forms receive them all.
        let values = VALUES
            .iter()
            .step_by(3)
            .map(move |value| encode(&[(name, value), (name, "2")]));
        values.collect::<Vec<_>>()
    })
    .collect();
    for route in web::all_routes().infos() {
        for method in &route.methods {
            let headers = [
                ("x-csrf-token", token.as_str()),
                ("content-type", "application/x-www-form-urlencoded"),
            ];
            if !route.path.contains('{') {
                continue;
            }
            for value in odd {
                let path = with_parameter(route.path, value);
                let answer = admin
                    .send(method.clone(), &path, &headers, String::new())
                    .await;
                sent += 1;
                assert!(
                    !answer.status.is_server_error(),
                    "{method} {path}: {}",
                    answer.status
                );
            }
        }
        if route.methods.contains(&Method::GET) && !route.plain {
            for query in &queries {
                let path = format!("{}?{query}", with_parameter(route.path, "1"));
                let answer = admin.get(&path).await;
                sent += 1;
                assert!(
                    !answer.status.is_server_error(),
                    "{path}: {}",
                    answer.status
                );
            }
        }
    }
    println!("{sent} requests");
    assert!(sent > 5000);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn no_form_breaks_the_server(db: PgPool) {
    let (site, mut admin) = furnished(db).await;
    let ids = ids(&site).await;
    let mut seen = BTreeSet::new();
    let mut all = Vec::new();
    for route in web::all_routes().infos() {
        if route.plain || !route.methods.contains(&Method::GET) {
            continue;
        }
        let addresses: Vec<_> = if route.path.contains('{') {
            ids.iter()
                .map(|id| with_parameter(route.path, id))
                .collect()
        } else {
            vec![route.path.to_owned()]
        };
        for address in addresses {
            for mut form in forms(&admin.get(&address).await.body) {
                if form.action.is_empty() {
                    form.action.clone_from(&address);
                }
                let names: Vec<_> = form.fields.iter().map(|(name, _)| name.clone()).collect();
                // One of each: the numbers of the objects do not matter.
                let kind: String = form
                    .action
                    .chars()
                    .filter(|c| !c.is_ascii_digit())
                    .collect();
                if seen.insert((kind, names)) {
                    all.push(form);
                }
            }
        }
    }
    assert!(all.len() > 40, "{}", all.len());
    // What would close the page for the next ones: the switches, the way out, the second factor.
    all.retain(|form| {
        !["/admin", "/logout", "/admin/reset-prices"].contains(&form.action.as_str())
    });
    all.sort_by_key(|form| LATER.iter().any(|word| form.action.contains(word)));
    let mut sent = 0;
    for form in &all {
        for (place, (name, _)) in form.fields.iter().enumerate() {
            if name == "csrf_token" {
                continue;
            }
            for value in VALUES {
                let mut fields = form.fields.clone();
                fields[place].1 = (*value).to_owned();
                let fields: Vec<_> = fields
                    .iter()
                    .map(|(n, v)| (n.as_str(), v.as_str()))
                    .collect();
                let answer = admin.post_raw(&form.action, &fields).await;
                sent += 1;
                assert!(
                    !answer.status.is_server_error(),
                    "{} with {name} = {value:?}: {}",
                    form.action,
                    answer.status
                );
            }
        }
    }
    println!("{} forms, {sent} requests", all.len());
    assert!(sent > 2000);
}

/// Number of rows and content of every table but the sessions, which remember the visit.
async fn content(site: &Site) -> Vec<(String, Option<String>)> {
    let sql = "SELECT relname::text FROM pg_class WHERE relkind = 'r' AND relname <> 'sessions'
               AND relnamespace = 'public'::regnamespace ORDER BY relname";
    let tables: Vec<String> = sqlx::query_scalar(sql).fetch_all(&site.db).await.unwrap();
    let mut all = Vec::new();
    for table in tables {
        let sql = format!("SELECT md5(string_agg(t::text, '|' ORDER BY t::text)) FROM {table} t");
        let hash = sqlx::query_scalar(sqlx::AssertSqlSafe(sql));
        all.push((table, hash.fetch_one(&site.db).await.unwrap()));
    }
    all
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn opening_a_page_changes_nothing(db: PgPool) {
    let (site, mut admin) = furnished(db).await;
    let ids = ids(&site).await;
    let before = content(&site).await;
    assert!(before.len() > 25);
    for route in web::all_routes().infos() {
        if route.methods.contains(&Method::GET) {
            for id in &ids {
                admin.get(&with_parameter(route.path, id)).await;
            }
        }
    }
    assert_eq!(content(&site).await, before);
}
