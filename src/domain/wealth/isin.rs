//! International number of a security.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsinProblem {
    /// Two letters, nine letters or digits, one digit.
    Format,
    /// The last digit does not match the others: a typing mistake.
    CheckDigit,
}

/// Capital letters only.
pub fn check_isin(isin: &str) -> Result<(), IsinProblem> {
    let bytes = isin.as_bytes();
    let is_right = bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..11]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        && bytes[11].is_ascii_digit();
    if !is_right {
        return Err(IsinProblem::Format);
    }
    // ISO 6166: each letter becomes a number (A = 10), then the Luhn check on all the digits.
    let digits = bytes.iter().flat_map(|byte| {
        let value = match byte {
            b'0'..=b'9' => byte - b'0',
            _ => byte - b'A' + 10,
        };
        [value / 10, value % 10]
            .into_iter()
            .skip(usize::from(value < 10))
    });
    let digits: Vec<u8> = digits.collect();
    let total: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(position, digit)| match (position % 2, digit * 2) {
            (0, _) => u32::from(*digit),
            (_, double) => u32::from(if double > 9 { double - 9 } else { double }),
        })
        .sum();
    if total.is_multiple_of(10) {
        Ok(())
    } else {
        Err(IsinProblem::CheckDigit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_numbers_are_accepted() {
        for isin in ["FR0000120271", "US0378331005", "LU1681043599"] {
            assert_eq!(check_isin(isin), Ok(()), "{isin}");
        }
    }

    #[test]
    fn a_typing_mistake_is_seen() {
        for (isin, problem) in [
            ("FR0000120272", IsinProblem::CheckDigit),
            ("FR0000120217", IsinProblem::CheckDigit),
            ("fr0000120271", IsinProblem::Format),
            ("FR000012027", IsinProblem::Format),
            ("FR00001202710", IsinProblem::Format),
            ("F\u{e9}000012027", IsinProblem::Format),
            ("", IsinProblem::Format),
        ] {
            assert_eq!(check_isin(isin), Err(problem), "{isin}");
        }
    }
}
