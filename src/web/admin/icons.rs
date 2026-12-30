//! Icon of an account, an asset or a subscription: its part of the forms, and the drawings
//! used when nothing is chosen.

use sqlx::PgConnection;

use super::{
    editor::{
        Abilities, Choice, Context, Control, Editor, Input, Object, Paths, Saved, Section, choices,
        paths,
    },
    list::{Cell, List, Row},
};
use crate::{
    db::{
        admin::icons::{self, DefaultIcon, IconInput, LogoChange, Owner},
        budget::subscriptions,
    },
    domain::icons::{Icon, IconChoice, Pictogram},
    picture::{self, Refusal},
    web::{
        error::AppError,
        form::{Fields, FormReader, FormState, checkbox_value},
        icons as drawings,
        page::{Page, read_id},
    },
};

pub fn pictogram_name(page: &Page, pictogram: Pictogram) -> String {
    page.t(&format!("pictogram.{}", pictogram.code()))
}

fn pictogram_choices(page: &Page) -> Vec<Choice> {
    Pictogram::ALL
        .iter()
        .map(|pictogram| Choice {
            drawing: Some(drawings::pictogram(*pictogram)),
            ..Choice::new(pictogram.code(), pictogram_name(page, *pictogram))
        })
        .collect()
}

/// Values of the icon fields, to add to the others of the object.
pub fn fill(form: &mut FormState, icon: &Icon) {
    let pictogram = icon.pictogram.map_or("", Pictogram::code);
    form.set("icon_choice", icon.choice.code().to_owned());
    form.set("pictogram", pictogram.to_owned());
    form.set("logo", checkbox_value(icon.logo.is_some()));
}

/// `known` is the icon and the name of an object already stored. `automatic` says what shows when
/// nothing is chosen.
pub fn section(page: &Page, known: Option<(&Icon, &str)>, automatic: String) -> Section {
    let options = choices(IconChoice::ALL, IconChoice::code, |choice| match choice {
        IconChoice::Auto => automatic.clone(),
        IconChoice::Pictogram => page.t("admin.icon.pictogram"),
        IconChoice::Logo => page.t("admin.icon.logo"),
    });
    let mut inputs = Vec::new();
    if let Some((icon, name)) = known {
        let drawing = page.item_icon(icon, name, 56);
        inputs.push(Input::new(page, "present_icon", Control::Drawing(drawing)));
    }
    inputs.push(Input::new(page, "icon_choice", Control::Radio(options)));
    let file = Input::new(page, "logo_file", Control::Picture);
    inputs.push(file.help(page.t("admin.help.logo_file")));
    if known.is_some_and(|(icon, _)| icon.logo.is_some()) {
        inputs.push(Input::new(page, "remove_logo", Control::Checkbox));
    }
    let mut pictograms = vec![Choice::new("", page.t("admin.icon.no_pictogram"))];
    pictograms.extend(pictogram_choices(page));
    inputs.push(Input::new(page, "pictogram", Control::Radio(pictograms)));
    Section::titled(page.t("admin.icon.title"), inputs)
}

fn refusal_text(page: &Page, refusal: Refusal) -> String {
    let with_side = |key: &str, width: u32, height: u32| {
        let (width, height) = (width.to_string(), height.to_string());
        let values = [("width", width.as_str()), ("height", height.as_str())];
        page.lang.text_with(key, &values)
    };
    match refusal {
        Refusal::TooHeavy => page.t("admin.icon.too_heavy"),
        Refusal::Format => page.t("admin.icon.bad_format"),
        Refusal::Animated => page.t("admin.icon.animated"),
        Refusal::Damaged => page.t("admin.icon.damaged"),
        Refusal::Side { width, height } => with_side("admin.icon.bad_side", width, height),
        Refusal::NotSquare { width, height } => with_side("admin.icon.not_square", width, height),
    }
}

/// What the form asks for. None when the picture is refused: the form says why.
pub async fn read(
    page: &Page,
    form: &mut FormReader<'_>,
    file: Option<Vec<u8>>,
    known: Option<&Icon>,
) -> Result<Option<IconInput>, AppError> {
    let mut choice = form
        .optional_choice("icon_choice", IconChoice::from_code)
        // Not sent: the choice stays.
        .or(known.map(|icon| icon.choice))
        .unwrap_or(IconChoice::Auto);
    let pictogram = form.optional_choice("pictogram", Pictogram::from_code);
    let removes_logo = form.checkbox("remove_logo");
    let logo = match file {
        Some(_) if removes_logo => {
            form.refuse("remove_logo", page.t("admin.icon.both"));
            return Ok(None);
        }
        Some(bytes) => {
            // Decoding a picture takes some time: not on the threads that answer.
            let redrawn = tokio::task::spawn_blocking(move || picture::redraw(&bytes));
            match redrawn.await.map_err(anyhow::Error::from)? {
                Ok(content) => {
                    choice = IconChoice::Logo;
                    LogoChange::Replace(content)
                }
                Err(refusal) => {
                    form.refuse("logo_file", refusal_text(page, refusal));
                    return Ok(None);
                }
            }
        }
        None if removes_logo => LogoChange::Remove,
        None => LogoChange::Keep,
    };
    Ok(Some(IconInput {
        choice,
        pictogram,
        logo,
    }))
}

/// Writes the icon with the rest of the object.
pub async fn write(
    page: &Page,
    db: &mut PgConnection,
    owner: Owner,
    input: &IconInput,
    had_logo: bool,
    saved: &mut Saved,
) -> Result<(), AppError> {
    icons::save(db, owner, input).await?;
    let has_logo = match input.logo {
        LogoChange::Keep => had_logo,
        LogoChange::Remove => false,
        LogoChange::Replace(_) => true,
    };
    if had_logo && has_logo && input.logo != LogoChange::Keep {
        saved.hidden_changes.push("logo");
    }
    saved.warning = match input.choice {
        IconChoice::Logo if !has_logo => Some(page.t("admin.icon.missing_logo")),
        IconChoice::Pictogram if input.pictogram.is_none() => {
            Some(page.t("admin.icon.missing_pictogram"))
        }
        _ => None,
    };
    Ok(())
}

pub struct DefaultIcons;

/// "Asset: ETF".
fn kind_name(page: &Page, kind: &str) -> String {
    let (owner_key, text) = match kind.split_once('.') {
        Some(("account", code)) => (
            "admin.field.account",
            page.t(&format!("wealth.account_kind.{code}")),
        ),
        Some((_, code)) => (
            "wealth.asset.one",
            page.t(&format!("wealth.asset_kind.{code}")),
        ),
        None => return kind.to_owned(),
    };
    format!("{} \u{b7} {text}", page.t(owner_key))
}

async fn find_default(db: &mut PgConnection, kind: &str) -> Result<Option<DefaultIcon>, AppError> {
    let mut all = icons::defaults(db).await?.into_iter();
    Ok(all.find(|known| known.kind == kind))
}

impl Editor for DefaultIcons {
    const PATHS: Paths = paths!("/admin/default-icons");
    const SUBJECT: &'static str = "default_icons";
    const ABILITIES: Abilities = Abilities::CHANGE;
    const UNIQUE_FIELD: &'static str = "pictogram";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        _query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let rows = icons::defaults(db).await?.into_iter().map(|default| {
            let icon = automatic_icon(default.pictogram);
            Row::linked(
                Self::PATHS.object(&default.kind),
                vec![
                    Cell::Text(kind_name(page, &default.kind)),
                    Cell::Drawing(page.item_icon(&icon, "", 42)),
                    Cell::Text(pictogram_name(page, default.pictogram)),
                ],
            )
        });
        let columns = ["kind", "icon", "pictogram"];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        Ok(find_default(db, key).await?.map(|default| Object {
            name: kind_name(page, &default.kind),
            form: FormState::new([("pictogram", default.pictogram.code().to_owned())]),
        }))
    }

    async fn sections(
        page: &Page,
        _db: &mut PgConnection,
        _key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let pictograms = Control::Radio(pictogram_choices(page));
        let input = Input::new(page, "pictogram", pictograms);
        Ok(vec![Section::new(vec![input])])
    }

    async fn save(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let pictogram = form.choice("pictogram", Pictogram::from_code);
        let (Some(kind), Some(pictogram)) = (key, pictogram) else {
            return Ok(None);
        };
        icons::save_default(db, kind, pictogram).await?;
        Ok(Some(Saved::new(kind)))
    }
}

const fn automatic_icon(pictogram: Pictogram) -> Icon {
    Icon {
        choice: IconChoice::Auto,
        pictogram: None,
        logo: None,
        of_kind: Some(pictogram),
    }
}

/// The icons of the subscriptions. The rest is on their own pages.
pub struct Subscriptions;

impl Editor for Subscriptions {
    const PATHS: Paths = paths!("/admin/subscriptions");
    const SUBJECT: &'static str = "subscriptions";
    const ABILITIES: Abilities = Abilities::CHANGE;
    const UNIQUE_FIELD: &'static str = "icon_choice";
    const HAS_FILE: bool = true;

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        _query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let all = subscriptions::all(db).await?.into_iter();
        let rows = all.map(|subscription| {
            let recurring = &subscription.recurring;
            Row::linked(
                Self::PATHS.object(subscription.id),
                vec![
                    Cell::Text(subscription.name.clone()),
                    Cell::Drawing(page.item_icon(&subscription.icon, &subscription.name, 42)),
                    Cell::Text(recurring.category_name.clone()),
                    Cell::Number(page.money(recurring.amount)),
                    Cell::Text(page.member(&recurring.member_name)),
                ],
            )
        });
        let columns = ["name", "icon", "category", "amount", "member"];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()))
    }

    async fn load(
        _page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let subscription = subscriptions::find(&mut *db, read_id(key)?).await?;
        Ok(subscription.map(|subscription| {
            let mut form = FormState::default();
            fill(&mut form, &subscription.icon);
            Object {
                name: subscription.name,
                form,
            }
        }))
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let id = read_id(key.unwrap_or_default())?;
        let known = subscriptions::find(&mut *db, id).await?;
        let known = known.ok_or(AppError::NotFound)?;
        let automatic = page.t("admin.icon.first_letter");
        let icon = Some((&known.icon, known.name.as_str()));
        Ok(vec![section(page, icon, automatic)])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let id = read_id(key.unwrap_or_default())?;
        let known = subscriptions::find(&mut *db, id).await?;
        let known = known.ok_or(AppError::NotFound)?;
        let icon = read(context.page, form, file, Some(&known.icon)).await?;
        let (true, Some(icon)) = (form.state.is_valid(), icon) else {
            return Ok(None);
        };
        let mut saved = Saved::new(id);
        let owner = Owner::Subscription(id);
        let had_logo = known.icon.logo.is_some();
        write(context.page, db, owner, &icon, had_logo, &mut saved).await?;
        Ok(Some(saved))
    }
}
