//! Whether an account may be archived, and what is in the way when not.
//!
//! An archived account is hidden wherever a balance is summed and written to
//! by nothing, so it has to be empty, and nothing may be about to use it. The
//! reasons span the ledger, goals, recurring transactions and settings, which
//! is why the answer is here rather than beside the column in `db::account`.

use crate::db::account::{self, Group};
use crate::db::setting::{self, key};
use crate::db::{AccountId, Db, goal, holding, recurring_txn, split, txn};
use crate::default_source::Source;
use crate::money::Cents;
use crate::savings_block::Block;
use anyhow::{Result, ensure};
use chrono::NaiveDate;

/// Every reason `id` may not be archived, each naming what to fix. Empty when
/// it may be.
///
/// The settings are read by walking the enums that own their keys, so a new
/// form or block is covered here without an edit.
pub fn blockers(db: &Db, id: AccountId, today: NaiveDate) -> Result<Vec<String>> {
    let account = account::get(db, id)?;
    let mut found = Vec::new();

    if txn::balance_at(db, id, today)? != Cents::ZERO {
        found.push("its balance is not zero".to_string());
    }
    // Counted rather than summed: a pair that cancels out still leaves the
    // account holding money in between.
    match txn::count_after(db, id, today)? {
        0 => {}
        1 => found.push("it has 1 ledger row dated after today".to_string()),
        n => found.push(format!("it has {n} ledger rows dated after today")),
    }
    match holding::list_for_account(db, id)?.len() {
        0 => {}
        1 => found.push("it has 1 fund on Funds".to_string()),
        n => found.push(format!("it has {n} funds on Funds")),
    }
    // Past one, goals and recurring transactions are counted, so that the
    // list stays short enough for the panel that draws it.
    let mut running = Vec::new();
    for recurring in recurring_txn::list(db)? {
        let named = recurring.account_id == id || recurring.to_account_id == Some(id);
        if named && !crate::recurring_txn::has_ended(&recurring, today)? {
            running.push(recurring.description);
        }
    }
    match running.as_slice() {
        [] => {}
        [one] => found.push(format!(
            "recurring transaction {:?} has not ended",
            crate::demo::text(one)
        )),
        many => found.push(format!(
            "{} recurring transactions naming it have not ended",
            many.len()
        )),
    }
    match goal::list(db, id)?.as_slice() {
        [] => {}
        [one] => found.push(format!(
            "goal {:?} is open in it",
            crate::demo::text(&one.name)
        )),
        many => found.push(format!("{} goals are open in it", many.len())),
    }
    if !goal::owed_to_checking(db, id)?.is_empty() {
        found.push("it still owes money back to checking".to_string());
    }
    // Off the column rather than through `account::checking`, which is an
    // error while no account, or more than one, is in the band.
    if account.group == Group::Checking {
        found.push("it is in the Checking band".to_string());
    }

    for split in split::list(db)? {
        if split.destination == split::Destination::Account(id) {
            found.push(format!(
                "Planning sends {} to it",
                crate::demo::text(&split.name)
            ));
        }
    }
    for source in Source::ALL {
        if setting::get(db, source.key())? == Some(id) {
            found.push(format!("it is the Default for {}", source.label()));
        }
    }
    for block in Block::ALL {
        if setting::get(db, block.key())? == Some(id) {
            found.push(format!("it is the Savings account for {}", block.label()));
        }
    }
    if setting::get(db, key::INVESTMENT_ACCOUNT)? == Some(id) {
        found.push("it is the Default for investment".to_string());
    }
    Ok(found)
}

/// Archive `id`, or refuse with every reason it may not be.
pub fn archive(db: &Db, id: AccountId, today: NaiveDate) -> Result<()> {
    let blockers = blockers(db, id, today)?;
    ensure!(
        blockers.is_empty(),
        "{} cannot be archived: {}",
        crate::demo::text(account::get(db, id)?.name.as_str()),
        blockers.join("; ")
    );
    account::set_archived(db, id, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::{Kind, TaxTreatment};
    use crate::db::goal::NewGoal;
    use crate::db::recurring_txn::{Cadence, NewRecurringTxn};
    use crate::db::setting::Key;
    use crate::db::txn::NewTxn;
    use crate::db::{self, GoalId};
    use crate::test_support::{day, split_named};

    /// A Saturday, so a weekend end date can fall on it.
    fn today() -> NaiveDate {
        day(2026, 8, 15)
    }

    /// `CHK` in the Checking band, and `SAV` with nothing pointing at it.
    fn db() -> (Db, AccountId, AccountId) {
        let db = db::open_in_memory().unwrap();
        let everyday = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, everyday, Group::Checking).unwrap();
        let rainy = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 1, None).unwrap();
        (db, everyday, rainy)
    }

    fn row(db: &Db, account_id: AccountId, date: NaiveDate, dollars: i64) {
        txn::insert(
            db,
            &NewTxn {
                date,
                cents: Cents::from_dollars(dollars),
                account_id,
                description: "row".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
    }

    fn goal(db: &Db, container_account_id: AccountId, name: &str) -> GoalId {
        goal::insert(
            db,
            &NewGoal {
                name: name.to_string(),
                container_account_id,
                base_cents: Cents::from_dollars(100),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap()
    }

    fn rent(from: AccountId, to: Option<AccountId>, end: Option<NaiveDate>) -> NewRecurringTxn {
        NewRecurringTxn {
            description: "Rent".to_string(),
            cents: Cents::from_dollars(10),
            account_id: from,
            to_account_id: to,
            cadence: Cadence::Monthly,
            anchor_date: day(2026, 1, 1),
            horizon: end,
        }
    }

    #[test]
    fn an_unused_account_archives() {
        let (db, _, rainy) = db();
        row(&db, rainy, day(2026, 7, 1), 50);
        row(&db, rainy, today(), -50);

        archive(&db, rainy, today()).unwrap();
        assert!(account::get(&db, rainy).unwrap().archived);
    }

    #[test]
    fn a_balance_refuses() {
        let (db, _, rainy) = db();
        row(&db, rainy, today(), 50);
        assert_eq!(
            blockers(&db, rainy, today()).unwrap(),
            ["its balance is not zero"]
        );
        assert!(archive(&db, rainy, today()).is_err());
        assert!(!account::get(&db, rainy).unwrap().archived);
    }

    /// The two come to nothing between them, so the balance alone would let
    /// this through and the account would hold money next week.
    #[test]
    fn offsetting_future_rows_still_refuse() {
        let (db, _, rainy) = db();
        row(&db, rainy, day(2026, 8, 20), 50);
        row(&db, rainy, day(2026, 8, 25), -50);
        assert_eq!(
            blockers(&db, rainy, today()).unwrap(),
            ["it has 2 ledger rows dated after today"]
        );
    }

    #[test]
    fn a_holding_refuses_even_at_a_zero_balance() {
        let (db, ..) = db();
        let brk = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            0,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        holding::insert(&db, brk, "USM", Cents::ZERO).unwrap();
        assert_eq!(
            blockers(&db, brk, today()).unwrap(),
            ["it has 1 fund on Funds"]
        );
    }

    #[test]
    fn a_running_recurring_transaction_refuses_on_either_side() {
        let (db, everyday, rainy) = db();
        let expected = "recurring transaction \"Rent\" has not ended";
        for rule in [
            rent(rainy, None, None),
            rent(everyday, Some(rainy), Some(day(2027, 1, 1))),
        ] {
            let id = recurring_txn::insert(&db, &rule).unwrap();
            assert_eq!(blockers(&db, rainy, today()).unwrap(), [expected]);
            recurring_txn::delete(&db, id).unwrap();
        }
    }

    #[test]
    fn an_ended_recurring_transaction_does_not_block() {
        let (db, _, rainy) = db();
        recurring_txn::insert(&db, &rent(rainy, None, Some(day(2026, 8, 14)))).unwrap();
        assert!(blockers(&db, rainy, today()).unwrap().is_empty());
    }

    #[test]
    fn a_weekend_end_blocks_until_its_monday_is_past() {
        let (db, _, rainy) = db();
        recurring_txn::insert(&db, &rent(rainy, None, Some(day(2026, 8, 15)))).unwrap();
        assert_eq!(blockers(&db, rainy, day(2026, 8, 17)).unwrap().len(), 1);
        assert!(blockers(&db, rainy, day(2026, 8, 18)).unwrap().is_empty());
    }

    #[test]
    fn an_open_goal_refuses_and_a_closed_one_does_not() {
        let (db, _, rainy) = db();
        let couch = goal(&db, rainy, "Couch");
        assert_eq!(
            blockers(&db, rainy, today()).unwrap(),
            ["goal \"Couch\" is open in it"]
        );
        goal::close(&db, couch).unwrap();
        assert!(blockers(&db, rainy, today()).unwrap().is_empty());
    }

    #[test]
    fn money_owed_back_to_checking_refuses() {
        let (db, _, rainy) = db();
        let couch = goal(&db, rainy, "Couch");
        goal::insert_allocation(&db, couch, today(), Cents(5_000), None, None).unwrap();
        goal::close_back_to_checking(&db, couch, today()).unwrap();
        assert_eq!(
            blockers(&db, rainy, today()).unwrap(),
            ["it still owes money back to checking"]
        );
    }

    #[test]
    fn the_checking_band_refuses() {
        let (db, everyday, _) = db();
        assert_eq!(
            blockers(&db, everyday, today()).unwrap(),
            ["it is in the Checking band"]
        );
    }

    /// Every key that names an account, each on its own.
    #[test]
    fn every_setting_naming_the_account_refuses() {
        let mut keys: Vec<Key<AccountId>> = vec![key::INVESTMENT_ACCOUNT];
        keys.extend(Source::ALL.map(Source::key));
        keys.extend(Block::ALL.map(Block::key));
        assert_eq!(keys.len(), 5);
        for key in keys {
            let (db, everyday, rainy) = db();
            setting::set(&db, key, rainy).unwrap();
            assert_eq!(blockers(&db, rainy, today()).unwrap().len(), 1, "{key}");
            setting::set(&db, key, everyday).unwrap();
            assert!(blockers(&db, rainy, today()).unwrap().is_empty(), "{key}");
        }
    }

    #[test]
    fn an_account_a_split_lands_in_cannot_be_archived() {
        let (db, everyday, rainy) = db();
        for name in ["Retirement", "Investment"] {
            let split = split_named(&db, name);
            let land_in = |id| {
                split::set_destination(&db, split, split::Destination::Account(id)).unwrap();
            };
            land_in(rainy);
            assert_eq!(
                blockers(&db, rainy, today()).unwrap(),
                [format!("Planning sends {name} to it")]
            );
            assert!(archive(&db, rainy, today()).is_err());
            land_in(everyday);
            assert!(blockers(&db, rainy, today()).unwrap().is_empty());
        }
    }

    #[test]
    fn every_reason_is_reported_at_once() {
        let (db, _, rainy) = db();
        row(&db, rainy, today(), 50);
        goal(&db, rainy, "Couch");
        setting::set(&db, Source::Transfer.key(), rainy).unwrap();
        let err = archive(&db, rainy, today()).unwrap_err().to_string();
        assert_eq!(
            err,
            "Rainy Day cannot be archived: its balance is not zero; \
             goal \"Couch\" is open in it; it is the Default for transfer"
        );
    }

    /// Counted past one, so the list always fits the panel that draws it.
    #[test]
    fn many_goals_or_recurring_transactions_are_one_reason_each() {
        let (db, _, rainy) = db();
        for name in ["Couch", "Vacation", "Bike"] {
            goal(&db, rainy, name);
        }
        for _ in 0..2 {
            recurring_txn::insert(&db, &rent(rainy, None, None)).unwrap();
        }
        assert_eq!(
            blockers(&db, rainy, today()).unwrap(),
            [
                "2 recurring transactions naming it have not ended",
                "3 goals are open in it",
            ]
        );
    }
}
