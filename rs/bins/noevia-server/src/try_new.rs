//! Who may try what is new before it is everybody's: the accounts named in `NOEVIA_TRY_NEW_ACCOUNTS`, nobody without
//! it. Each of them finds a switch in Settings for each such thing (`web/src/v2/data/try-new.ts`), and every one of
//! them starts off. The flag opens nothing: every page and every route asks for itself, as before.

/// Account ids, with commas between them. Unset or empty: nobody.
pub const ACCOUNTS_ENV: &str = "NOEVIA_TRY_NEW_ACCOUNTS";
/// Its name in `GET /api/features`, there only for those accounts.
pub const FLAG: &str = "tryNew";

/// The accounts of [`ACCOUNTS_ENV`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accounts(Vec<String>);

impl Accounts {
    /// A comma too many is no reason not to start: empty entries are skipped. Anything else that can't be an account id
    /// (a name, a `*`, an address) refuses startup, because it would quietly do nothing.
    pub fn parse(raw: Option<&str>) -> Result<Accounts, String> {
        raw.unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| {
                if uuid_shaped(id) {
                    Ok(id.to_owned())
                } else {
                    Err(format!(
                        "{ACCOUNTS_ENV}: every entry must be an account id (36 characters, small letters), with commas between"
                    ))
                }
            })
            .collect::<Result<_, _>>()
            .map(Accounts)
    }

    pub fn has(&self, account: &str) -> bool {
        self.0.iter().any(|id| id == account)
    }
}

pub(crate) fn uuid_shaped(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "00000000-0000-4000-8000-0000000000a1";
    const TWO: &str = "00000000-0000-4000-8000-0000000000b2";

    #[test]
    fn nobody_unless_named() {
        for empty in [None, Some(""), Some("  "), Some(","), Some(" , ,")] {
            let list = Accounts::parse(empty).unwrap();
            assert!(!list.has(ONE) && !list.has(""), "{empty:?}");
        }
        let one = Accounts::parse(Some(ONE)).unwrap();
        assert!(one.has(ONE) && !one.has(TWO) && !one.has(""));
        let both = Accounts::parse(Some(&format!(" {ONE} , {TWO}"))).unwrap();
        assert!(both.has(ONE) && both.has(TWO));
    }

    #[test]
    fn a_comma_too_many_is_skipped() {
        for raw in [
            format!("{ONE},"),
            format!(",{ONE}"),
            format!("{ONE},,"),
            format!(" {ONE} , , "),
        ] {
            let list = Accounts::parse(Some(&raw)).unwrap();
            assert!(list == Accounts(vec![ONE.to_owned()]), "{raw}");
            assert!(!list.has(""), "{raw}: an empty entry is nobody");
        }
        let both = Accounts::parse(Some(&format!("{ONE},,{TWO},"))).unwrap();
        assert!(both.has(ONE) && both.has(TWO));
    }

    #[test]
    fn what_is_no_account_id_refuses_startup() {
        let odd = [
            "*".to_owned(),
            "everybody".to_owned(),
            "1".to_owned(),
            format!("{ONE},*"),
            format!("{ONE},,{}", &TWO[1..]),
            format!("{ONE} {TWO}"),
            ONE.to_uppercase(),
        ];
        for raw in odd {
            let said = Accounts::parse(Some(&raw)).unwrap_err();
            assert!(said.starts_with(ACCOUNTS_ENV), "{raw}: {said}");
        }
    }
}
