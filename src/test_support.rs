//! Fixtures every module's `mod tests` builds from, and the one loop they all
//! walk.
//!
//! The fixtures are here for the reason they were always here: both were
//! written out once per test module, so a change to either meant finding
//! twenty copies. [`walk_until`] is here for a different one -- it is a
//! *mechanism* rather than a fixture, the bound that keeps a test walk from
//! becoming a hang, and a per-module copy of a safety rule is a rule half the
//! modules will be missing. What does *not* live here is anything a module
//! chose -- each `today()` names a different day, picked for the schedule or
//! the deadline that module's tests turn on, and a shared one would be a
//! fixture nobody selected.
//!
//! Every figure reachable from here is invented; see the no-real-data rule in
//! `AGENTS.md`.

use crate::db::account::{Account, Group, Kind, TaxTreatment};
use crate::db::{self, AccountId, Db, SplitId, split};
use crate::plan_line::{Line, Names};

pub use jluszcz_finance_utils::testing::day;

/// A retirement plan in round invented figures.
pub fn retirement_plan() -> db::retirement_plan::Plan {
    use crate::money::Cents;
    use crate::rate::BasisPoints;
    db::retirement_plan::Plan {
        everyday: Cents::from_dollars(40_000),
        mortgage: Cents::from_dollars(12_000),
        mortgage_end_age: 62,
        health_pre65: Cents::from_dollars(6_000),
        health_65plus: Cents::from_dollars(4_000),
        health_growth: BasisPoints(100),
        social_security: Cents::from_dollars(20_000),
        social_security_age: 68,
        tax_rate: BasisPoints(1_000),
        savings_outside: Cents::from_dollars(10_000),
        savings_401k: Cents::from_dollars(20_000),
        return_working: BasisPoints(400),
        return_retired: BasisPoints(200),
        plan_through_age: 90,
        target_age: 60,
        inflation: BasisPoints(300),
        as_of_year: 2026,
    }
}

/// The name `AGENTS.md`'s fixture vocabulary pairs with a code, by kind.
///
/// The pairing is stated once here rather than at each fixture, because a
/// second reading of it -- `SAV` named `Savings`, say -- is exactly what the
/// table forbids: `Group::label` already prints that word, and an account
/// sharing a band's label makes an Overview row ambiguous to assert against.
/// An unknown code panics rather than inventing a name, since a fixture
/// reaching for one is a fixture that has left the vocabulary.
fn name_of(kind: Kind, code: &str) -> &'static str {
    let named = match kind {
        Kind::Cash => match code {
            "CHK" => Some("Everyday"),
            "SAV" => Some("Rainy Day"),
            "BKR" => Some("Brokerage"),
            "NST" => Some("Nest Egg"),
            _ => None,
        },
        Kind::Credit => match code {
            "CC1" => Some("Card One"),
            "CC2" => Some("Card Two"),
            "CC3" => Some("Card Three"),
            "CHK" => Some("Everyday Card"),
            _ => None,
        },
        Kind::Investment => match code {
            "BRK" => Some("Holdings"),
            "RET" => Some("Long Haul"),
            "ROTH" => Some("Untaxed Pot"),
            "HSA" => Some("Health Pot"),
            _ => None,
        },
    };
    named.unwrap_or_else(|| {
        panic!(
            "{code} is not a {} code in AGENTS.md's fixture table",
            kind.as_str()
        )
    })
}

/// An account as a fresh import would have written it: named for its code out
/// of the vocabulary table, banded where its kind defaults, sorted by id, and
/// no color.
///
/// A fixture wanting one of those four different says so with struct-update
/// syntax -- `Account { group: Group::Checking, ..cash(1, "CHK") }` -- so what
/// a test varies is the only thing it spells out.
fn account(id: i64, code: &str, kind: Kind) -> Account {
    Account {
        id: AccountId(id),
        code: code.into(),
        name: name_of(kind, code).into(),
        kind,
        // One less than the id, so a fixture's accounts come back in the order
        // it listed them without every caller counting.
        sort: id - 1,
        group: crate::db::account::default_group(kind),
        color: None,
        // `None` for a cash or credit account, which the schema refuses to
        // pair with a treatment. Every investment account must carry one, and
        // `Taxable` is this fixture's answer -- the ordinary brokerage
        // account rather than a special case, and a fixture wanting a
        // different treatment overrides it with struct-update syntax, the
        // way it already overrides the color and the group.
        tax_treatment: (kind == Kind::Investment).then_some(TaxTreatment::Taxable),
        retirement: false,
        tax_free: None,
        archived: false,
    }
}

/// A cash account: `CHK`, `SAV`, `BKR` or `NST`, in the `Savings` band every
/// imported cash account starts in.
pub fn cash(id: i64, code: &str) -> Account {
    account(id, code, Kind::Cash)
}

/// A credit account: `CC1`, `CC2`, `CC3`, or `CHK` again -- the one code
/// naming two accounts, which is what `UNIQUE (code, kind)` exists for.
pub fn credit(id: i64, code: &str) -> Account {
    account(id, code, Kind::Credit)
}

/// An investment account: `BRK`, `RET`, `ROTH` or `HSA`, taxable unless a
/// fixture overrides it.
///
/// Named from the same table `cash` and `credit` read, so a fixture takes a
/// code and gets a name rather than restating the pairing. No name here is
/// `Taxable`, `Investment` or any other word `TaxTreatment::label` or
/// `Group::label` already prints.
pub fn investment(id: i64, code: &str) -> Account {
    account(id, code, Kind::Investment)
}

/// The fund name `AGENTS.md`'s fund vocabulary pairs with a ticker.
///
/// A second table beside [`name_of`]'s: a fund fixture takes a ticker rather
/// than an account code, and the two vocabularies never share a codespace.
/// Naming no real fund family, so a test that needs a fund's name in the
/// database passes this rather than a literal of its own, which is why the
/// pairing is pinned here rather than invented per call site. An unknown
/// ticker panics, for [`name_of`]'s reason: a fixture reaching for one has
/// left the vocabulary.
pub fn fund_name(ticker: &str) -> &'static str {
    match ticker {
        "TDF45" => "Target 2045 Fund",
        "TDF35" => "Target 2035 Fund",
        "USM" => "Total Market Index Fund",
        "ISM" => "International Stock Index Fund",
        "USB" => "Total Bond Index Fund",
        "ISB" => "International Bond Index Fund",
        "UNC" => "Overseas Growth Fund",
        _ => panic!("{ticker} is not a fund ticker in AGENTS.md's fixture table"),
    }
}

/// The split of that name. A test names a split where the app never does, so
/// one that is gone panics rather than answering `None`.
pub fn split_named(db: &Db, name: &str) -> SplitId {
    split_line(db, name)
        .split()
        .expect("a split's line carries its id")
}

/// The line of the split of that name, at its place in `db`'s list.
pub fn split_line(db: &Db, name: &str) -> Line {
    let splits = split::list(db).unwrap();
    let index = splits.iter().position(|s| s.name == name);
    let index = index.unwrap_or_else(|| panic!("no split called {name}"));
    Line::Split {
        id: splits[index].id,
        index,
    }
}

/// [`split_line`] among the splits every database starts with, for a fixture
/// that holds no database of its own. [`starting_names`] is what names it.
pub fn starting_split(name: &str) -> Line {
    split_line(&db::open_in_memory().unwrap(), name)
}

/// What every line is called in a database nobody has touched.
pub fn starting_names() -> Names {
    Names::load(&db::open_in_memory().unwrap()).unwrap()
}

/// How many steps [`walk_until`] takes before it calls a state unreachable.
///
/// Far past the longest walk any fixture has -- the longest of them is a
/// screen's rows, and no screen has two hundred. What the bound catches is
/// "never", not "slowly".
pub const WALK_LIMIT: usize = 200;

/// Step a fixture until it reaches the state a test is about, or panic naming
/// what never happened: `walk_until!(form.focus == field, form.next_field())`
/// is the state first, then the step meant to reach it.
///
/// What makes the bound worth its line is that the step at the end of a list
/// is a *no-op* rather than an error: `next_field` past the last field and
/// `select_next` on the last row both leave the fixture exactly where it was.
/// So a state a regression has made unreachable does not fail the test --
/// nothing moves, the condition stays false, and the loop spins at full speed
/// for as long as the machine is on. The bound is what turns that hang back
/// into a red test.
macro_rules! walk_until {
    ($reached:expr, $step:expr $(,)?) => {{
        let mut steps = 0;
        while !$reached {
            assert!(
                steps < $crate::test_support::WALK_LIMIT,
                "`{}` never held: {} x `{}` did not reach it",
                stringify!($reached),
                $crate::test_support::WALK_LIMIT,
                stringify!($step),
            );
            $step;
            steps += 1;
        }
    }};
}

pub(crate) use walk_until;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::AccountColor;

    #[test]
    fn one_code_names_a_cash_account_and_the_card_drawn_on_it() {
        assert_eq!(cash(1, "CHK").name.as_str(), "Everyday");
        assert_eq!(credit(2, "CHK").name.as_str(), "Everyday Card");
    }

    /// The band a fixture does not name is the one an import would have
    /// written, so a fixture and a seeded database describe the same account.
    #[test]
    fn an_account_defaults_to_its_kinds_band() {
        assert_eq!(cash(1, "SAV").group, Group::Savings);
        assert_eq!(credit(1, "CC1").group, Group::Credit);
    }

    /// The one kind whose fixture must carry a treatment, so `investment`
    /// cannot mirror `cash` and `credit`'s bare `None` -- the schema's paired
    /// `CHECK` would refuse the row.
    #[test]
    fn an_investment_fixture_is_taxable_by_default() {
        let a = investment(1, "RET");
        assert_eq!(a.name.as_str(), "Long Haul");
        assert_eq!(a.group, Group::Investment);
        assert_eq!(a.tax_treatment, Some(TaxTreatment::Taxable));
    }

    #[test]
    fn fund_name_reads_the_vocabulary_table() {
        assert_eq!(fund_name("USM"), "Total Market Index Fund");
        assert_eq!(fund_name("UNC"), "Overseas Growth Fund");
    }

    #[test]
    #[should_panic(expected = "XYZ is not a fund ticker")]
    fn a_ticker_outside_the_vocabulary_panics() {
        fund_name("XYZ");
    }

    #[test]
    fn struct_update_syntax_overrides_only_what_it_names() {
        let a = Account {
            group: Group::Checking,
            color: Some(AccountColor::Teal),
            ..cash(2, "NST")
        };

        assert_eq!(a.id, AccountId(2));
        assert_eq!(a.name.as_str(), "Nest Egg");
        assert_eq!(a.sort, 1);
        assert_eq!(a.group, Group::Checking);
        assert_eq!(a.color, Some(AccountColor::Teal));
    }

    #[test]
    #[should_panic(expected = "XYZ is not a cash code")]
    fn a_code_outside_the_vocabulary_panics() {
        cash(1, "XYZ");
    }

    #[test]
    fn a_walk_stops_the_moment_it_reaches_the_state() {
        let mut at = 0;
        walk_until!(at == 3, at += 1);
        assert_eq!(at, 3);
    }

    /// The whole reason for the bound. A step at the end of a list moves
    /// nothing, so a state it can no longer reach leaves the condition false
    /// forever -- and a test that spins is a test that never goes red.
    #[test]
    #[should_panic(expected = "never held")]
    fn a_state_the_step_cannot_reach_fails_rather_than_spinning() {
        let mut at = 0;
        walk_until!(at == 4, at = (at + 1).min(3));
    }
}
