//! Saved scenarios: save, open, duplicate, delete, list, compare. Each module only says what a
//! scenario is worth.

use askama::Template;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use jiff::Timestamp;
use rust_decimal::Decimal;
use tower_sessions::Session;

use super::view::FieldView;
use crate::{
    db::scenarios::{self, Scenario, ScenarioInput},
    domain::money::to_cents,
    format::read_number,
    i18n::Lang,
    modules::Module,
    simulators::{Failure, form::Inputs},
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState},
        page::{Page, Plain, go_to, is_htmx, read_id, render},
    },
};

pub const NAME_LENGTH: usize = 100;
/// Characters of a name in the buttons of the comparison, on a phone.
const SHORT_NAME: usize = 24;
pub const NOTES_LENGTH: usize = 5000;
const COMPARED: std::ops::RangeInclusive<usize> = 2..=3;

fn module_of(page: &Page) -> Result<Module, AppError> {
    page.section.ok_or(AppError::NotFound)
}

/// Texts that differ in French: the loan pages say "tu", the two others "vous".
struct Voice {
    name_missing: &'static str,
    choose: &'static str,
    not_found: &'static str,
}

const fn voice(module: Module) -> Voice {
    match module {
        Module::Loan => Voice {
            name_missing: "scenario.familiar.name_missing",
            choose: "scenario.familiar.choose",
            not_found: "scenario.familiar.not_found",
        },
        _ => Voice {
            name_missing: "scenario.formal.name_missing",
            choose: "scenario.formal.choose",
            not_found: "scenario.formal.not_found",
        },
    }
}

/// Top of a simulator: title, buttons, name of the open scenario.
pub struct Head {
    pub title: String,
    /// The form whose values are saved.
    pub form_id: &'static str,
    /// Address of the module.
    pub base: &'static str,
    /// Proposed in the empty field of the name.
    pub example_name: String,
    pub has_notes: bool,
    pub scenario: Option<Scenario>,
    /// A field shown next to the title.
    pub field: Option<FieldView>,
}

impl Page {
    /// Name of the person, or "deleted account".
    pub fn person(&self, name: &Option<String>) -> String {
        let name = name.clone();
        name.unwrap_or_else(|| self.t("scenario.deleted_account"))
    }

    /// "Created by Partner1 on 29/12/2026 · changed by...".
    pub fn scenario_history(&self, scenario: &Scenario) -> String {
        self.lang.text_with(
            "scenario.history",
            &[
                ("created_by", &self.person(&scenario.created_by)),
                ("created_on", &self.day(&scenario.created_at)),
                ("updated_by", &self.person(&scenario.updated_by)),
                ("updated_on", &self.day(&scenario.updated_at)),
                ("updated_time", &self.time(&scenario.updated_at)),
            ],
        )
    }

    /// "created by Partner1 · changed by Partner2 on 29/12/2026 at 10:55", in the lists.
    pub fn scenario_authors(&self, scenario: &Scenario) -> String {
        self.lang.text_with(
            "scenario.authors",
            &[
                ("created_by", &self.person(&scenario.created_by)),
                ("updated_by", &self.person(&scenario.updated_by)),
                ("updated_on", &self.day(&scenario.updated_at)),
                ("updated_time", &self.time(&scenario.updated_at)),
            ],
        )
    }

    pub fn scenario_change(&self, scenario: &Scenario) -> String {
        self.lang.text_with(
            "scenario.change",
            &[
                ("updated_by", &self.person(&scenario.updated_by)),
                ("updated_on", &self.day(&scenario.updated_at)),
            ],
        )
    }

    /// A name that fits in a small button.
    pub fn shortened(&self, name: &str) -> String {
        if name.chars().count() <= SHORT_NAME {
            return name.to_owned();
        }
        let start: String = name.chars().take(SHORT_NAME - 1).collect();
        format!("{start}\u{2026}")
    }

    pub fn day(&self, time: &Timestamp) -> String {
        let time = time.to_zoned_datetime(self.now.time_zone().clone());
        self.lang.short_date(time.date())
    }

    pub fn time(&self, time: &Timestamp) -> String {
        let time = time.to_zoned_datetime(self.now.time_zone().clone());
        time.strftime("%H:%M").to_string()
    }
}

pub async fn find(state: &AppState, page: &Page, id: &str) -> Result<Scenario, AppError> {
    let found = scenarios::find(&state.db, module_of(page)?, read_id(id)?).await?;
    found.ok_or(AppError::NotFound)
}

#[derive(Template)]
#[template(path = "simulator/_save_mistakes.html")]
struct SaveMistakes {
    page: Page,
    mistakes: Vec<(String, String)>,
}

/// Name and notes of a scenario, and what is wrong with them.
pub fn read_infos(lang: Lang, module: Module, fields: &Fields) -> (FormState, String, String) {
    let mut infos = FormReader::new(lang, fields);
    let name = infos.text("name", NAME_LENGTH);
    if name.is_empty() {
        infos.refuse("name", lang.text(voice(module).name_missing));
    }
    let notes = infos.text("notes", NOTES_LENGTH);
    (infos.state, name, notes)
}

/// Saves what is typed: a new scenario, or the open one when `id` is given. `inputs` holds the
/// reasons of a refusal when the form is wrong.
pub async fn save(
    state: &AppState,
    page: Page,
    session: &Session,
    headers: &HeaderMap,
    fields: &Fields,
    id: Option<&str>,
    inputs: Result<Inputs, Vec<(String, String)>>,
) -> Result<Response, AppError> {
    let module = module_of(&page)?;
    let open = match id {
        Some(id) => Some(find(state, &page, id).await?.id),
        None => None,
    };
    let user_id = page.user_id()?;
    let lang = page.lang;
    let (infos, name, notes) = read_infos(lang, module, fields);
    let mut mistakes: Vec<_> = [("name", "scenario.name"), ("notes", "scenario.notes")]
        .into_iter()
        .map(|(field, key)| (lang.text(key), infos.error(field).to_owned()))
        .filter(|(_, message)| !message.is_empty())
        .collect();
    let inputs = match inputs {
        Ok(inputs) => inputs,
        Err(others) => {
            mistakes.extend(others);
            Inputs::new()
        }
    };
    if !mistakes.is_empty() {
        return render(&SaveMistakes { page, mistakes });
    }
    let input = ScenarioInput {
        name,
        notes,
        inputs,
    };
    let id = match open {
        Some(id) => {
            if !scenarios::update(&state.db, module, id, &input, user_id).await? {
                return Err(AppError::NotFound);
            }
            id
        }
        None => scenarios::add(&state.db, module, &input, user_id).await?,
    };
    let text = page.with("scenario.saved", "name", &input.name);
    flash::add(session, Message::success(text)).await?;
    let address = scenario_address(module, id);
    if is_htmx(headers) {
        return Ok((StatusCode::OK, [("hx-redirect", address)]).into_response());
    }
    Ok(go_to(&address))
}

fn scenario_address(module: Module, id: i64) -> String {
    format!("{}/scenarios/{id}", module.path())
}

/// "Flat in Lyon" gives "Flat in Lyon (copy)", cut to fit in the field.
fn copy_name(page: &Page, name: &str) -> String {
    let suffix = page.t("scenario.copy_suffix");
    let kept = NAME_LENGTH - suffix.chars().count() - 1;
    let start: String = name.chars().take(kept).collect();
    format!("{start} {suffix}")
}

/// Copies the saved version, not what is being typed.
pub async fn duplicate(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let module = module_of(&page)?;
    let original = find(&state, &page, &id).await?;
    let user_id = page.user_id()?;
    let copy = ScenarioInput {
        name: copy_name(&page, &original.name),
        notes: original.notes,
        inputs: original.inputs,
    };
    let id = scenarios::add(&state.db, module, &copy, user_id).await?;
    let text = page.with("scenario.duplicated", "name", &copy.name);
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to(&scenario_address(module, id)))
}

#[derive(Template)]
#[template(path = "simulator/delete.html")]
struct DeletePage {
    page: Page,
    module: Module,
    scenario: Scenario,
    description: String,
}

pub async fn ask_delete(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let module = module_of(&page)?;
    let scenario = find(&state, &page, &id).await?;
    let description = page.lang.text_with(
        "scenario.delete_text",
        &[
            ("name", &scenario.name),
            ("updated_by", &page.person(&scenario.updated_by)),
            ("updated_on", &page.day(&scenario.updated_at)),
        ],
    );
    render(&DeletePage {
        page,
        module,
        scenario,
        description,
    })
}

pub async fn delete(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let module = module_of(&page)?;
    let scenario = find(&state, &page, &id).await?;
    if !scenarios::delete(&state.db, module, scenario.id).await? {
        return Err(AppError::NotFound);
    }
    let text = page.with("scenario.deleted", "name", &scenario.name);
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to(&format!("{}/scenarios", module.path())))
}

/// Something to know before reading the figures of a scenario.
pub struct Notice {
    pub class: &'static str,
    pub text: String,
}

impl Notice {
    pub fn warning(text: String) -> Self {
        Self {
            class: "edit-text",
            text,
        }
    }

    pub fn mistake(text: String) -> Self {
        Self {
            class: "error-text",
            text,
        }
    }
}

/// Why a scenario has no figures: something to correct in it, or missing tax parameters.
pub fn failure_notice(
    page: &Page,
    failure: &Failure,
    to_correct: &str,
    missing_parameters: &str,
) -> Notice {
    match failure {
        Failure::Mistakes(_) => Notice::mistake(page.t(to_correct)),
        Failure::MissingParameters(missing) => {
            Notice::warning(page.with(missing_parameters, "year", missing.year.to_string()))
        }
    }
}

/// A scenario in the list, with what it is worth today.
pub struct ListedScenario {
    pub scenario: Scenario,
    /// What tells it apart next to its name: a year, a kind of loan.
    pub subject: String,
    pub figure: String,
    pub figure_class: &'static str,
    pub details: Vec<String>,
    pub notices: Vec<Notice>,
}

#[derive(Template)]
#[template(path = "simulator/scenarios.html")]
struct ListPage {
    page: Page,
    module: Module,
    title: String,
    empty_text: String,
    instructions: String,
    scenarios: Vec<ListedScenario>,
}

pub struct ListTexts {
    pub title: &'static str,
    pub empty: &'static str,
    pub instructions: &'static str,
}

pub fn list(
    page: Page,
    texts: &ListTexts,
    scenarios: Vec<ListedScenario>,
) -> Result<Response, AppError> {
    render(&ListPage {
        module: module_of(&page)?,
        title: page.t(texts.title),
        empty_text: page.t(texts.empty),
        instructions: page.t(texts.instructions),
        page,
        scenarios,
    })
}

/// The scenarios to compare, in the order asked, or why it cannot be done.
pub async fn chosen(
    state: &AppState,
    page: &Page,
    query: &Fields,
) -> Result<Result<Vec<Scenario>, String>, AppError> {
    let module = module_of(page)?;
    let mut ids: Vec<i64> = Vec::new();
    // Boxes ticked in the list give "ids=1&ids=2"; a hand-written address can say "ids=1,2".
    for part in query.all("ids").flat_map(|value| value.split(',')) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some(id) = read_number(part) else {
            let start: String = part.chars().take(20).collect();
            return Ok(Err(page.with("scenario.compare.bad_id", "id", start)));
        };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if !COMPARED.contains(&ids.len()) {
        // French says "0 choisi", in the singular.
        let key = voice(module).choose;
        let form = if ids.len() > 1 { "other" } else { "one" };
        let count = ids.len().to_string();
        return Ok(Err(page.with(&format!("{key}.{form}"), "count", count)));
    }
    let mut found = scenarios::among(&state.db, module, &ids).await?;
    let is_missing = |id: &&i64| !found.iter().any(|scenario| scenario.id == **id);
    let missing: Vec<_> = ids.iter().filter(is_missing).map(i64::to_string).collect();
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return Ok(Err(page.with(voice(module).not_found, "ids", missing)));
    }
    found.sort_by_key(|scenario| ids.iter().position(|id| *id == scenario.id));
    Ok(Ok(found))
}

/// A scenario being compared.
pub struct Column {
    pub scenario: Scenario,
    pub subject: String,
    pub notices: Vec<Notice>,
}

pub struct Cell {
    pub text: String,
    pub is_best: bool,
}

pub struct Row {
    pub label: String,
    pub class: &'static str,
    /// One per scenario.
    pub cells: Vec<Cell>,
}

impl Row {
    /// Of the scenario in this column.
    pub fn cell(&self, rank: impl Plain<usize>) -> &Cell {
        &self.cells[rank.plain()]
    }
}

pub struct Section {
    pub title: String,
    pub rows: Vec<Row>,
}

pub struct Comparison {
    pub title: String,
    pub caution: String,
    /// Written in bold after the caution, then the rest of the sentence.
    pub emphasis: String,
    pub after_emphasis: String,
    /// What the highlighted cells are: "best value".
    pub best: String,
    pub columns: Vec<Column>,
    pub sections: Vec<Section>,
}

#[derive(Template)]
#[template(path = "simulator/compare.html")]
struct ComparePage {
    page: Page,
    module: Module,
    comparison: Comparison,
}

#[derive(Template)]
#[template(path = "simulator/cannot_compare.html")]
struct CannotComparePage {
    page: Page,
    module: Module,
    title: String,
    reason: String,
}

pub fn compare(page: Page, comparison: Comparison) -> Result<Response, AppError> {
    render(&ComparePage {
        module: module_of(&page)?,
        page,
        comparison,
    })
}

pub fn cannot_compare(page: Page, title: String, reason: String) -> Result<Response, AppError> {
    render(&CannotComparePage {
        module: module_of(&page)?,
        page,
        title,
        reason,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Best {
    Highest,
    Lowest,
}

/// Which values of a row to highlight, compared to the cent, as shown. A missing value does not
/// take part. Nothing is highlighted under two values, or when they are all equal.
pub fn best_values(values: &[Option<Decimal>], best: Best) -> Vec<bool> {
    let known: Vec<_> = values.iter().flatten().copied().map(to_cents).collect();
    let (lowest, highest) = (known.iter().min(), known.iter().max());
    let target = match best {
        Best::Highest => highest,
        Best::Lowest => lowest,
    };
    let is_worth_it = known.len() > 1 && lowest != highest;
    values
        .iter()
        .map(|value| is_worth_it && value.map(to_cents).as_ref() == target)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::dec;

    #[test]
    fn the_best_values_of_a_row() {
        let values = [Some(dec!(10.001)), None, Some(dec!(10.004)), Some(dec!(12))];
        let expected = |marks: [bool; 4]| marks.to_vec();
        assert_eq!(
            best_values(&values, Best::Lowest),
            expected([true, false, true, false])
        );
        assert_eq!(
            best_values(&values, Best::Highest),
            expected([false, false, false, true])
        );
        assert_eq!(best_values(&values[..3], Best::Lowest), [false; 3]);
        assert_eq!(best_values(&values[..2], Best::Lowest), [false; 2]);
    }
}
