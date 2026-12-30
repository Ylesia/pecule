//! Icon of an account, an asset or a subscription.

use super::coded::coded;

coded!(
    /// A drawing of `static/pictograms/`.
    Pictogram {
        Stock = "stock",
        Etf = "etf",
        Crypto = "crypto",
        Fund = "fund",
        Bond = "bond",
        SavingsBook = "savings_book",
        EuroFund = "euro_fund",
        RealEstate = "real_estate",
        EmployeeSavings = "employee_savings",
        Other = "other",
    }
);

coded!(
    /// What an administrator chose.
    IconChoice {
        Auto = "auto",
        Pictogram = "pictogram",
        Logo = "logo",
    }
);

/// What is stored about an icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    pub choice: IconChoice,
    pub pictogram: Option<Pictogram>,
    /// Hash of a picture sent by an administrator.
    pub logo: Option<String>,
    /// Drawing of the kind of the account or of the asset. None for a subscription, which shows
    /// its first letter.
    pub of_kind: Option<Pictogram>,
}

/// What to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drawing<'a> {
    Pictogram(Pictogram),
    Logo(&'a str),
    Letter(String),
}

impl Icon {
    /// There is always something to draw: a choice without content is automatic again.
    pub fn drawing(&self, name: &str) -> Drawing<'_> {
        match (self.choice, &self.logo, self.pictogram) {
            (IconChoice::Logo, Some(hash), _) => Drawing::Logo(hash),
            (IconChoice::Pictogram, _, Some(pictogram)) => Drawing::Pictogram(pictogram),
            _ => self.automatic(name),
        }
    }

    fn automatic(&self, name: &str) -> Drawing<'_> {
        if let Some(pictogram) = self.of_kind {
            return Drawing::Pictogram(pictogram);
        }
        name.trim()
            .chars()
            .next()
            .map_or(Drawing::Pictogram(Pictogram::Other), |letter| {
                Drawing::Letter(letter.to_uppercase().collect())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(choice: IconChoice) -> Icon {
        Icon {
            choice,
            pictogram: None,
            logo: None,
            of_kind: Some(Pictogram::Etf),
        }
    }

    #[test]
    fn a_choice_without_content_is_automatic() {
        for choice in IconChoice::ALL {
            let drawing = Drawing::Pictogram(Pictogram::Etf);
            assert_eq!(icon(*choice).drawing("Example"), drawing);
        }
    }

    #[test]
    fn the_choice_decides_even_when_both_contents_are_there() {
        let full = |choice| Icon {
            pictogram: Some(Pictogram::Bond),
            logo: Some("abc".to_owned()),
            ..icon(choice)
        };
        assert_eq!(full(IconChoice::Logo).drawing(""), Drawing::Logo("abc"));
        let drawing = Drawing::Pictogram(Pictogram::Bond);
        assert_eq!(full(IconChoice::Pictogram).drawing(""), drawing);
    }

    #[test]
    fn a_subscription_shows_its_first_letter() {
        let icon = Icon {
            of_kind: None,
            ..icon(IconChoice::Auto)
        };
        let letter = |name| icon.clone().drawing(name).to_owned_letter();
        assert_eq!(letter(" \u{e9}cole"), Some("\u{c9}".to_owned()));
        assert_eq!(letter(" "), None);
    }

    impl Drawing<'_> {
        fn to_owned_letter(&self) -> Option<String> {
            match self {
                Self::Letter(letter) => Some(letter.clone()),
                _ => None,
            }
        }
    }
}
