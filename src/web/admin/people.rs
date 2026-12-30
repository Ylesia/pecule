//! Accounts used to log in, and members of the household.

use sqlx::PgConnection;

use super::{
    editor::{
        Choice, Context, Control, Deletion, Editor, Input, Object, Paths, Saved, Section, paths,
    },
    list::{Cell, List, Row},
};
use crate::{
    auth::{MAX_USERNAME_CHARS, is_valid_username, password_problem},
    db::{
        self,
        admin::people::{self, MemberRow, User, UserInput},
    },
    web::{
        error::AppError,
        form::{Fields, FormReader, FormState, checkbox_value},
        login::account_key,
        page::{Page, read_id},
    },
};

const MEMBER_NAME_CHARS: usize = 50;
pub const LAST_ORDER: i32 = 32_767;

pub struct Users;

async fn find_user(db: &mut PgConnection, key: &str) -> Result<Option<User>, AppError> {
    Ok(people::users(db, Some(read_id(key)?)).await?.pop())
}

impl Editor for Users {
    const PATHS: Paths = paths!("/admin/users");
    const SUBJECT: &'static str = "users";
    /// Closed instead: the history keeps its name.
    const ABILITIES: super::editor::Abilities = super::editor::Abilities {
        delete: false,
        ..super::editor::Abilities::ALL
    };
    const UNIQUE_FIELD: &'static str = "username";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        _query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let rows = people::users(db, None).await?.into_iter().map(|user| {
            let last_login = user.last_login_at.map(|time| page.date_time(&time));
            Row::linked(
                Self::PATHS.object(user.id),
                vec![
                    Cell::Text(user.username),
                    Cell::Text(user.member_name.unwrap_or_default()),
                    Cell::Flag(user.is_admin),
                    Cell::Flag(user.is_active),
                    Cell::Flag(user.has_two_factor),
                    Cell::Text(last_login.unwrap_or_default()),
                ],
            )
        });
        let columns = [
            "username",
            "member",
            "is_admin",
            "is_active",
            "two_factor",
            "last_login_at",
        ];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()))
    }

    async fn load(
        _page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        Ok(find_user(db, key).await?.map(|user| Object {
            form: FormState::new([
                ("username", user.username.clone()),
                ("is_admin", checkbox_value(user.is_admin)),
                ("is_active", checkbox_value(user.is_active)),
            ]),
            name: user.username,
        }))
    }

    fn blank(_page: &Page, _query: &Fields) -> FormState {
        FormState::new([("is_active", checkbox_value(true))])
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let known = match key {
            Some(key) => find_user(db, key).await?,
            None => None,
        };
        let password_help = if key.is_some() {
            page.t("admin.help.new_password")
        } else {
            page.t("setup.password_help")
        };
        let username = Control::Text {
            max: MAX_USERNAME_CHARS,
        };
        let mut inputs = vec![
            Input::new(page, "username", username).help(page.t("admin.help.username")),
            Input::new(page, "password", Control::Password).help(password_help),
            Input::new(page, "password_again", Control::Password),
            Input::new(page, "is_admin", Control::Checkbox).help(page.t("admin.help.is_admin")),
            Input::new(page, "is_active", Control::Checkbox).help(page.t("admin.help.user_active")),
        ];
        if known.is_some_and(|user| user.has_two_factor) {
            let reset = Input::new(page, "reset_two_factor", Control::Checkbox);
            inputs.push(reset.help(page.t("admin.help.reset_two_factor")));
        }
        Ok(vec![Section::new(inputs)])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let page = context.page;
        let input = UserInput {
            username: form.required_text("username", MAX_USERNAME_CHARS),
            is_admin: form.checkbox("is_admin"),
            is_active: form.checkbox("is_active"),
        };
        if !input.username.is_empty() && !is_valid_username(&input.username) {
            form.refuse("username", page.t("setup.problem.username"));
        }
        let reset_two_factor = form.checkbox("reset_two_factor");
        let password = form.password("password");
        let is_new_password = key.is_none() || !password.is_empty();
        if is_new_password {
            if let Some(problem) = password_problem(password, &input.username) {
                form.refuse("password", page.t(problem));
            } else if password != form.password("password_again") {
                form.refuse("password_again", page.t("setup.problem.password_again"));
            }
        }
        let id = key.map(read_id).transpose()?;
        if let Some(id) = id
            && !(input.is_admin && input.is_active)
        {
            people::lock_users(db).await?;
            if !people::has_other_admin(db, id).await? {
                let field = if input.is_admin {
                    "is_active"
                } else {
                    "is_admin"
                };
                form.refuse(field, page.t("admin.problem.last_admin"));
            }
        }
        if !form.state.is_valid() {
            return Ok(None);
        }
        let hash = if is_new_password {
            let password = password.to_owned();
            Some(context.state.passwords.hash(password).await?)
        } else {
            None
        };
        let id = match (id, &hash) {
            (Some(id), _) => {
                people::update_user(db, id, &input, hash.as_deref()).await?;
                id
            }
            (None, Some(hash)) => people::add_user(db, &input, hash).await?,
            // A new account always has a password.
            (None, None) => return Ok(None),
        };
        let mut saved = Saved::new(id);
        // The box itself is always empty: only what it did is written in the log.
        form.state.set("reset_two_factor", String::new());
        if reset_two_factor && db::two_factor::remove(&mut *db, id).await? {
            saved.hidden_changes.push("two_factor");
        }
        if is_new_password {
            saved.hidden_changes.push("password");
            // Who gets a new password can use it at once.
            let account = account_key(&context.state.config.secret_key, &input.username);
            db::login_attempts::forgive_account(&mut *db, &account).await?;
        }
        Ok(Some(saved))
    }
}

pub struct Members;

async fn find_member(db: &mut PgConnection, key: &str) -> Result<Option<MemberRow>, AppError> {
    Ok(people::members(db, Some(read_id(key)?)).await?.pop())
}

/// Accounts without a member, and the one of this member.
async fn free_users(
    db: &mut PgConnection,
    known: Option<&MemberRow>,
) -> Result<Vec<User>, AppError> {
    let mut users = people::users(db, None).await?;
    let own = known.and_then(|member| member.user_id);
    users.retain(|user| user.member_name.is_none() || Some(user.id) == own);
    Ok(users)
}

impl Editor for Members {
    const PATHS: Paths = paths!("/admin/members");
    const SUBJECT: &'static str = "members";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        _query: &Fields,
    ) -> Result<List, AppError> {
        let rows = people::members(db, None).await?.into_iter().map(|member| {
            Row::linked(
                Self::PATHS.object(member.id),
                vec![
                    Cell::Text(context.page.member(&member.name)),
                    Cell::Text(member.username.unwrap_or_default()),
                    Cell::Number(member.sort_order.to_string()),
                ],
            )
        });
        let columns = ["name", "user", "sort_order"];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        Ok(find_member(db, key).await?.map(|member| {
            let user = member.user_id.map(|id| id.to_string());
            Object {
                name: page.member(&member.name),
                form: FormState::new([
                    ("name", member.name.unwrap_or_default()),
                    ("user", user.unwrap_or_default()),
                    ("sort_order", member.sort_order.to_string()),
                ]),
            }
        }))
    }

    fn blank(_page: &Page, _query: &Fields) -> FormState {
        FormState::new([("sort_order", "0".to_owned())])
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let known = match key {
            Some(key) => find_member(db, key).await?,
            None => None,
        };
        let order = sort_order_input(page);
        if known.as_ref().is_some_and(|member| member.name.is_none()) {
            let name = Control::Fixed(page.t("member.shared"));
            let name = Input::new(page, "name", name).help(page.t("admin.help.shared_member"));
            return Ok(vec![Section::new(vec![name, order])]);
        }
        let mut users = vec![Choice::new("", page.t("admin.choice.no_user"))];
        for user in free_users(db, known.as_ref()).await? {
            users.push(Choice::new(user.id, user.username));
        }
        let name = Control::Text {
            max: MEMBER_NAME_CHARS,
        };
        Ok(vec![Section::new(vec![
            Input::new(page, "name", name),
            Input::new(page, "user", Control::Select(users)).help(page.t("admin.help.member_user")),
            order,
        ])])
    }

    async fn save(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let known = match key {
            Some(key) => find_member(db, key).await?,
            None => None,
        };
        let order = form.whole_number("sort_order", 0, LAST_ORDER);
        if let Some(shared) = known.as_ref().filter(|member| member.name.is_none()) {
            let Some(order) = order else {
                return Ok(None);
            };
            people::update_member(db, shared.id, None, None, order).await?;
            return Ok(Some(Saved::new(shared.id)));
        }
        let name = form.required_text("name", MEMBER_NAME_CHARS);
        let users = free_users(db, known.as_ref()).await?;
        let user_id = form.optional_choice("user", |typed| {
            let id = read_id(typed).ok()?;
            users.iter().any(|user| user.id == id).then_some(id)
        });
        let (true, Some(order)) = (form.state.is_valid(), order) else {
            return Ok(None);
        };
        let id = match known {
            Some(member) => {
                people::update_member(db, member.id, Some(&name), user_id, order).await?;
                member.id
            }
            None => people::add_member(db, &name, user_id, order).await?,
        };
        Ok(Some(Saved::new(id)))
    }

    async fn delete(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        let member = find_member(db, key).await?.ok_or(AppError::NotFound)?;
        if member.name.is_none() {
            let reason = context.page.t("admin.problem.shared_member");
            return Ok(Deletion::Refused(reason));
        }
        people::delete_member(db, member.id).await?;
        Ok(Deletion::Done)
    }
}

pub fn sort_order_input(page: &Page) -> Input {
    Input::new(page, "sort_order", Control::Whole).help(page.t("admin.help.sort_order"))
}
