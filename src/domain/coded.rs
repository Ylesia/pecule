//! Lists of choices. Each value has one code, used in the database, in the forms and in the names
//! of the texts.

macro_rules! coded {
    ($(#[$doc:meta])* $name:ident { $($(#[$value_doc:meta])* $value:ident = $code:tt),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize, sqlx::Type,
        )]
        #[sqlx(type_name = "text")]
        pub enum $name {
            $(
                $(#[$value_doc])*
                #[serde(rename = $code)]
                #[sqlx(rename = $code)]
                $value,
            )+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$value),+];

            pub const fn code(self) -> &'static str {
                match self {
                    $(Self::$value => $code),+
                }
            }

            #[allow(dead_code, reason = "some lists are only written, never read")]
            pub fn from_code(code: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.code() == code)
            }
        }
    };
}

pub(crate) use coded;
