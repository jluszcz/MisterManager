//! The `setting` table: one row per key, values stored as `TEXT`.
//!
//! Keys are not written at call sites. Each one is a `Key<T>` constant in
//! [`key`] below, carrying both the string and the type of the value stored
//! under it, so a caller cannot mistype a key or read one at the wrong type.
//! Both failures are silent otherwise: every reader has a fallback, so a
//! mistyped key reads as "not configured" and quietly supplies a default.
//!
//! The key decides the type, at both ends:
//!
//! ```
//! use mistermanager::db::{self, setting::{self, key}};
//! use mistermanager::money::Cents;
//! let db = db::open_in_memory().unwrap();
//! setting::set(&db, key::PLANNING_TARGET, Cents::from_dollars(10_000)).unwrap();
//! let target: Option<Cents> = setting::get(&db, key::PLANNING_TARGET).unwrap();
//! assert_eq!(target, Some(Cents::from_dollars(10_000)));
//! ```
//!
//! so a percentage cannot be stored under a key that holds an amount:
//!
//! ```compile_fail
//! use mistermanager::db::{self, setting::{self, key}};
//! use mistermanager::rate::BasisPoints;
//! let db = db::open_in_memory().unwrap();
//! setting::set(&db, key::PLANNING_TARGET, BasisPoints(3_500)).unwrap();
//! ```

use super::date;
use super::{AccountId, Db, GoalId};
use crate::money::Cents;
use crate::rate::BasisPoints;
use anyhow::{Context, Result, anyhow};
use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;

/// A setting key, and the type of the value stored under it.
pub struct Key<T> {
    name: &'static str,
    value: PhantomData<T>,
}

impl<T> Key<T> {
    pub const fn new(name: &'static str) -> Self {
        Key {
            name,
            value: PhantomData,
        }
    }

    pub const fn name(self) -> &'static str {
        self.name
    }
}

// Derived `Copy`/`Clone`/`Debug` would each demand the same bound of `T`,
// which is wrong: a `Key` holds no `T`, only the promise of one.
impl<T> Copy for Key<T> {}

impl<T> Clone for Key<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> fmt::Debug for Key<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({:?})", self.name)
    }
}

impl<T> fmt::Display for Key<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// A type that can be stored in the `setting` table.
///
/// `decode` describes the shape it expected and the text it got; naming the
/// key is [`get`]'s job, since only the caller knows it.
pub trait Value: Sized {
    fn encode(&self) -> String;
    fn decode(raw: &str) -> Result<Self>;
}

/// Integer-backed values: everything that is an `i64` under a newtype.
macro_rules! integer_value {
    ($type:ty, $wrap:expr, $unwrap:expr) => {
        impl Value for $type {
            fn encode(&self) -> String {
                #[allow(clippy::redundant_closure_call)]
                $unwrap(self).to_string()
            }

            fn decode(raw: &str) -> Result<Self> {
                let n: i64 = raw
                    .parse()
                    .map_err(|_| anyhow!("is not an integer: {raw:?}"))?;
                #[allow(clippy::redundant_closure_call)]
                Ok($wrap(n))
            }
        }
    };
}

integer_value!(i64, |n| n, |v: &i64| *v);
integer_value!(Cents, Cents, |v: &Cents| v.0);
integer_value!(BasisPoints, BasisPoints, |v: &BasisPoints| v.0);
integer_value!(GoalId, GoalId, |v: &GoalId| v.0);
integer_value!(AccountId, AccountId, |v: &AccountId| v.0);

/// A mark: `1` or `0`, and nothing else accepted back.
///
/// Deliberately strict where `integer_value!` above is not permissive either:
/// a flag stored as `""`, `"no"` or `"false"` is a corrupt setting rather
/// than a falsy one, and decoding it as `false` would silently un-mark
/// something the owner marked.
impl Value for bool {
    fn encode(&self) -> String {
        match self {
            true => "1".to_string(),
            false => "0".to_string(),
        }
    }

    fn decode(raw: &str) -> Result<Self> {
        match raw {
            "1" => Ok(true),
            "0" => Ok(false),
            other => Err(anyhow!("is not a flag: {other:?}")),
        }
    }
}

impl Value for String {
    fn encode(&self) -> String {
        self.clone()
    }

    fn decode(raw: &str) -> Result<Self> {
        Ok(raw.to_string())
    }
}

impl Value for NaiveDate {
    fn encode(&self) -> String {
        date::iso(*self)
    }

    fn decode(raw: &str) -> Result<Self> {
        date::parse(raw, 0).map_err(|_| anyhow!("is not a YYYY-MM-DD date: {raw:?}"))
    }
}

pub fn get<T: Value>(db: &Db, key: Key<T>) -> Result<Option<T>> {
    match get_raw(db, key.name)? {
        None => Ok(None),
        Some(raw) => T::decode(&raw)
            .map(Some)
            .with_context(|| format!("setting {key}")),
    }
}

/// [`get`], falling back to `default` when the key is unset.
///
/// A malformed *stored* value is still an error -- only an absent one takes
/// the fallback.
pub fn get_or<T: Value>(db: &Db, key: Key<T>, default: T) -> Result<T> {
    Ok(get(db, key)?.unwrap_or(default))
}

pub fn set<T: Value>(db: &Db, key: Key<T>, value: T) -> Result<()> {
    set_raw(db, key.name, &value.encode())
}

/// Remove a key, so it reads as unset.
///
/// Deliberately not an error when the key was never there: this is how a
/// feature is switched *off*, and both callers clear a pair of keys of which
/// one is routinely already absent. An absent key is the "not configured"
/// state every reader already handles.
pub fn clear<T>(db: &Db, key: Key<T>) -> Result<()> {
    db.conn
        .execute("DELETE FROM setting WHERE key = ?1", params![key.name])?;
    Ok(())
}

/// Every setting in the database, read in one query.
///
/// [`get`] prepares a statement per key, which is what a caller wanting one
/// setting should pay. `plan::settings_from_db` wants ten, and it sits on the
/// path every Planning render takes -- the screen and the report both -- so
/// the ten round-trips were ten answers to one question.
///
/// The keys are still not written at call sites: a snapshot is read through
/// the same [`Key`] constants the table is, so this buys the round-trips back
/// without giving up what [`key`] exists for. A key absent from the map is a
/// key that is unset, which is the state every reader already handles.
///
/// **It is a read, not a view.** The rows are the ones the `SELECT` saw, and
/// nothing refreshes them, so a snapshot outliving the call that took it
/// quotes settings the database has since moved off. `PAY_PERIODS_PER_YEAR`
/// is one of the ten it carries and is editable on the Planning screen, which
/// is the same hazard "nothing holds the pay cadence across a reload" already
/// names for a *field* -- and a snapshot is the more convenient way to make
/// it, since it holds every other key beside it. Take one where the work is
/// done and drop it there; `plan::settings_from_db` builds and spends one
/// inside a single call, which is the shape to copy.
pub struct Snapshot(HashMap<String, String>);

impl Snapshot {
    /// [`get`], against the rows already read.
    pub fn get<T: Value>(&self, key: Key<T>) -> Result<Option<T>> {
        match self.0.get(key.name) {
            None => Ok(None),
            Some(raw) => T::decode(raw)
                .map(Some)
                .with_context(|| format!("setting {key}")),
        }
    }

    /// [`get_or`], against the rows already read.
    pub fn get_or<T: Value>(&self, key: Key<T>, default: T) -> Result<T> {
        Ok(self.get(key)?.unwrap_or(default))
    }
}

/// Read the whole `setting` table at once, for a caller wanting several keys.
pub fn all(db: &Db) -> Result<Snapshot> {
    let mut stmt = db.conn.prepare("SELECT key, value FROM setting")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(Snapshot(super::collect_rows(rows)?.into_iter().collect()))
}

fn get_raw(db: &Db, key: &str) -> Result<Option<String>> {
    let value = db
        .conn
        .query_row(
            "SELECT value FROM setting WHERE key = ?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(value)
}

fn set_raw(db: &Db, key: &str, value: &str) -> Result<()> {
    db.conn.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// Every setting the app reads or writes.
///
/// The gates' goal-id keys are deliberately not here: they belong to
/// `gate::Gate`, which pairs each with the goal-name substring it is matched
/// by. See `src/gate.rs`. Likewise the Planning lines' destination keys
/// belong to `plan_line::Line`. See `src/plan_line.rs`.
pub mod key {
    use super::Key;
    use crate::db::AccountId;
    use crate::money::Cents;
    use crate::rate::BasisPoints;
    use chrono::NaiveDate;

    /// `Constants!E2`.
    pub const TAX_RATE: Key<BasisPoints> = Key::new("tax.rate_bp");
    /// `Constants!G2`. The days between two paydays are
    /// `calc::period_days` of it rather than a key of their own: the sheet
    /// carries both in `G2` and `H2`, and two cells for one cadence can
    /// disagree.
    pub const PAY_PERIODS_PER_YEAR: Key<i64> = Key::new("pay.periods_per_year");
    /// `Constants!J2`.
    pub const WORKBOOK_TODAY: Key<NaiveDate> = Key::new("dates.workbook_today");
    /// `Constants!K2`.
    pub const BIRTH_DATE: Key<NaiveDate> = Key::new("dates.birth_date");
    /// Gross annual salary, what the Retirement screen states savings as a
    /// multiple of. No sheet carries one, so `mm import` carries it across a
    /// `--replace` rather than reading it.
    pub const ANNUAL_SALARY: Key<Cents> = Key::new("retirement.annual_salary");

    /// The international share *of the equity remainder*, in basis points.
    ///
    /// One key rather than one per side: two keys for one fact can disagree,
    /// which is the reason only `Constants!G2` is imported for the pay
    /// cadence. Domestic is what is left.
    pub const INTL_EQUITY_SHARE: Key<BasisPoints> = Key::new("allocation.intl_equity_share");
    /// The investment account the Fund source's line of the waterfall is
    /// bought into, which is what the Funds screen recommends a fund from.
    ///
    /// Not that split's own destination: that names the *cash* account
    /// the money lands in, or nothing when it leaves as a withdrawal, and
    /// the brokerage it is spent in afterwards is a second fact. Nothing is
    /// spent on the answer, so a stale id reads as unset rather than as a
    /// corrupt database -- `default_source::Source`'s stance, for its reason.
    pub const INVESTMENT_ACCOUNT: Key<AccountId> = Key::new("allocation.investment_account_id");

    /// `Planning!D1`.
    pub const PLANNING_TARGET: Key<Cents> = Key::new("planning.target");
    /// `Planning!J11`.
    pub const PLANNING_BUFFER: Key<Cents> = Key::new("planning.buffer");
    /// `Planning!D3`, `Excess (Fixed)`.
    pub const PINNED_EXCESS: Key<Cents> = Key::new("plan.pinned_excess_cents");
    /// When [`PINNED_EXCESS`] was pinned. Absent for a pin that came from the
    /// import, which transcribes `Planning!D3` and has no date to go with it,
    /// so the drift line must render without one.
    pub const PINNED_AT: Key<NaiveDate> = Key::new("plan.pinned_at");
    /// What the last payday written under the pin put on the Fund source's
    /// line, when it repaid checking.
    ///
    /// Writing that payday clears the debt it planned, so the pinned plan no
    /// longer says what left to be invested. `transfer::execute` writes it,
    /// `plan::pin` and `plan::unpin` clear it, as does moving the Fund source
    /// in `split`, and `fund::investment` is its
    /// one reader.
    pub const PINNED_INVESTMENT: Key<Cents> = Key::new("plan.pinned_investment_cents");
    /// What the goals asked when [`PINNED_EXCESS`] was pinned, which a
    /// goals-first plan runs off until it is unpinned.
    ///
    /// `plan::pin` alone sets it; `plan::unpin` and the import clear it. Absent for a pin that
    /// came from the import, or one made while the asks could not be read.
    pub const PINNED_ASKS: Key<Cents> = Key::new("plan.pinned_asks_cents");
    /// `Planning!E19`.
    pub const BILL_PAYMENT_CAP: Key<Cents> = Key::new("planning.bill_payment_cap");
    /// `Planning!E20`.
    pub const MOM_AND_DAD_ANNUAL: Key<Cents> = Key::new("planning.mom_and_dad_annual");
    /// `Planning!E24`.
    pub const GOALS_FLOOR: Key<Cents> = Key::new("planning.goals_floor");

    /// `Planning!F19`.
    pub const BILL_PAYMENT_PCT: Key<BasisPoints> = Key::new("planning.bill_payment_pct");

    /// Whether the Planning screen's Biweekly Expenses figure counts this
    /// constant.
    ///
    /// Three keys rather than a column, because a constant has no row of its
    /// own to carry a mark -- a bill does, and carries it as
    /// `bill.counts_as_expense`. Nothing pairs a key with the constant it
    /// marks at a call site: `plan_rows::Target::counts_as_expense_key` is
    /// the one place, for the reason `gate::Gate` owns its own key.
    pub const BILL_PAYMENT_CAP_COUNTS_AS_EXPENSE: Key<bool> =
        Key::new("planning.counts_as_expense.bill_payment_cap");
    pub const MOM_AND_DAD_ANNUAL_COUNTS_AS_EXPENSE: Key<bool> =
        Key::new("planning.counts_as_expense.mom_and_dad_annual");
    pub const GOALS_FLOOR_COUNTS_AS_EXPENSE: Key<bool> =
        Key::new("planning.counts_as_expense.goals_floor");

    /// How far ahead a recurring transaction generates, in months, capped per
    /// recurring transaction by `recurring_txn.horizon`. Three by default: a
    /// workbook *is* a calendar year, but the app spans years, and these
    /// recurring transactions are not stable a year out.
    pub const RECURRING_TXN_HORIZON_MONTHS: Key<i64> = Key::new("recurring_txn.horizon_months");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn round_trips_every_value_type() {
        let db = db::open_in_memory().unwrap();

        assert_eq!(get(&db, key::PLANNING_TARGET).unwrap(), None);

        set(&db, key::PLANNING_TARGET, Cents::from_dollars(10_000)).unwrap();
        assert_eq!(
            get(&db, key::PLANNING_TARGET).unwrap(),
            Some(Cents::from_dollars(10_000))
        );

        set(&db, key::PAY_PERIODS_PER_YEAR, 26).unwrap();
        assert_eq!(get(&db, key::PAY_PERIODS_PER_YEAR).unwrap(), Some(26));

        set(&db, key::BILL_PAYMENT_PCT, BasisPoints(1_500)).unwrap();
        assert_eq!(
            get(&db, key::BILL_PAYMENT_PCT).unwrap(),
            Some(BasisPoints(1_500))
        );

        set(&db, key::TAX_RATE, BasisPoints(625)).unwrap();
        assert_eq!(get(&db, key::TAX_RATE).unwrap(), Some(BasisPoints(625)));

        let d = NaiveDate::from_ymd_opt(2026, 8, 27).unwrap();
        set(&db, key::PINNED_AT, d).unwrap();
        assert_eq!(get(&db, key::PINNED_AT).unwrap(), Some(d));

        let note: Key<String> = Key::new("planning.pinned_note");
        set(&db, note, "hello".to_string()).unwrap();
        assert_eq!(get(&db, note).unwrap().as_deref(), Some("hello"));

        let goal: Key<GoalId> = Key::new("some.goal_id");
        set(&db, goal, GoalId(7)).unwrap();
        assert_eq!(get(&db, goal).unwrap(), Some(GoalId(7)));

        let account: Key<AccountId> = Key::new("some.account_id");
        set(&db, account, AccountId(3)).unwrap();
        assert_eq!(get(&db, account).unwrap(), Some(AccountId(3)));
    }

    /// A mark is stored as `1` or `0` and nothing else. Anything else in the
    /// column is a corrupt setting rather than a falsy one: a reader that
    /// took `""` or `"no"` for false would silently un-mark a row the owner
    /// marked.
    #[test]
    fn a_flag_round_trips_as_one_or_zero_and_refuses_anything_else() {
        let db = db::open_in_memory().unwrap();
        let k: Key<bool> = Key::new("some.flag");

        assert_eq!(get(&db, k).unwrap(), None);

        set(&db, k, true).unwrap();
        assert_eq!(get_raw(&db, k.name()).unwrap().as_deref(), Some("1"));
        assert_eq!(get(&db, k).unwrap(), Some(true));

        set(&db, k, false).unwrap();
        assert_eq!(get_raw(&db, k.name()).unwrap().as_deref(), Some("0"));
        assert_eq!(get(&db, k).unwrap(), Some(false));

        set_raw(&db, k.name(), "true").unwrap();
        assert!(get(&db, k).is_err());
    }

    #[test]
    fn malformed_stored_values_are_rejected_and_name_their_key() {
        let db = db::open_in_memory().unwrap();

        set_raw(&db, key::PLANNING_TARGET.name(), "not-a-number").unwrap();
        let err = get(&db, key::PLANNING_TARGET).unwrap_err();
        assert!(err.to_string().contains("planning.target"), "{err}");

        set_raw(&db, key::PAY_PERIODS_PER_YEAR.name(), "twenty-six").unwrap();
        assert!(get(&db, key::PAY_PERIODS_PER_YEAR).is_err());

        // US-style date, not the YYYY-MM-DD everything else stores.
        set_raw(&db, key::PINNED_AT.name(), "08/27/2026").unwrap();
        assert!(get(&db, key::PINNED_AT).is_err());
    }

    /// The fallback is for an *absent* key. A stored value that cannot be
    /// decoded must still be an error, or a corrupt setting would quietly
    /// become the default.
    #[test]
    fn get_or_takes_the_default_only_when_the_key_is_unset() {
        let db = db::open_in_memory().unwrap();
        assert_eq!(
            get_or(&db, key::PLANNING_TARGET, Cents::from_dollars(10_000)).unwrap(),
            Cents::from_dollars(10_000)
        );

        set(&db, key::PLANNING_TARGET, Cents::from_dollars(9_000)).unwrap();
        assert_eq!(
            get_or(&db, key::PLANNING_TARGET, Cents::from_dollars(10_000)).unwrap(),
            Cents::from_dollars(9_000)
        );

        set_raw(&db, key::PLANNING_TARGET.name(), "rubbish").unwrap();
        assert!(get_or(&db, key::PLANNING_TARGET, Cents::from_dollars(10_000)).is_err());
    }

    /// A snapshot answers the same questions [`get`] does, so a caller
    /// batching its reads gets the same values it would one at a time --
    /// including the decoding, which is where the `Key<T>` pairing earns its
    /// place.
    #[test]
    fn a_snapshot_reads_the_same_values_one_key_at_a_time_would() {
        let db = db::open_in_memory().unwrap();
        let d = NaiveDate::from_ymd_opt(2026, 8, 27).unwrap();
        set(&db, key::PLANNING_TARGET, Cents::from_dollars(10_000)).unwrap();
        set(&db, key::PAY_PERIODS_PER_YEAR, 26).unwrap();
        set(&db, key::BILL_PAYMENT_PCT, BasisPoints(1_500)).unwrap();
        set(&db, key::PINNED_AT, d).unwrap();

        let snapshot = all(&db).unwrap();

        assert_eq!(
            snapshot.get(key::PLANNING_TARGET).unwrap(),
            Some(Cents::from_dollars(10_000))
        );
        assert_eq!(snapshot.get(key::PAY_PERIODS_PER_YEAR).unwrap(), Some(26));
        assert_eq!(
            snapshot.get(key::BILL_PAYMENT_PCT).unwrap(),
            Some(BasisPoints(1_500))
        );
        assert_eq!(snapshot.get(key::PINNED_AT).unwrap(), Some(d));
    }

    /// A key absent from the map is a key that is unset, which is the state
    /// every reader already handles -- and a stored value that cannot be
    /// decoded is still an error naming its key, exactly as it is through
    /// [`get_or`]. A snapshot that quietly defaulted a corrupt setting would
    /// be a second reading of the table.
    #[test]
    fn a_snapshot_defaults_an_absent_key_and_refuses_a_malformed_one() {
        let db = db::open_in_memory().unwrap();
        assert_eq!(
            all(&db)
                .unwrap()
                .get_or(key::PLANNING_TARGET, Cents::from_dollars(10_000))
                .unwrap(),
            Cents::from_dollars(10_000)
        );

        set_raw(&db, key::PLANNING_TARGET.name(), "rubbish").unwrap();

        let err = all(&db)
            .unwrap()
            .get_or(key::PLANNING_TARGET, Cents::from_dollars(10_000))
            .unwrap_err();
        assert!(err.to_string().contains("planning.target"), "{err}");
    }

    #[test]
    fn set_overwrites() {
        let db = db::open_in_memory().unwrap();
        let k: Key<i64> = Key::new("k");
        set(&db, k, 1).unwrap();
        set(&db, k, 2).unwrap();
        assert_eq!(get(&db, k).unwrap(), Some(2));
    }

    /// Unpinning has to remove the key, not write a sentinel: `compute` reads
    /// `Option<Cents>` and a zero pin is a legitimate value meaning "no excess
    /// this period".
    #[test]
    fn clearing_a_key_makes_it_read_as_unset() {
        let db = db::open_in_memory().unwrap();
        set(&db, key::PINNED_EXCESS, Cents::from_dollars(17_500)).unwrap();
        assert!(get(&db, key::PINNED_EXCESS).unwrap().is_some());

        clear(&db, key::PINNED_EXCESS).unwrap();

        assert_eq!(get(&db, key::PINNED_EXCESS).unwrap(), None);
    }

    /// Unpinning a plan that was never pinned is a no-op, not a failure --
    /// `p` is a toggle and the two keys are cleared together, so one of them
    /// is routinely already absent.
    #[test]
    fn clearing_a_key_that_was_never_set_is_not_an_error() {
        let db = db::open_in_memory().unwrap();
        clear(&db, key::PINNED_AT).unwrap();
        assert_eq!(get(&db, key::PINNED_AT).unwrap(), None);
    }

    #[test]
    fn clearing_one_key_leaves_its_neighbours_alone() {
        let db = db::open_in_memory().unwrap();
        let d = NaiveDate::from_ymd_opt(2026, 8, 14).unwrap();
        set(&db, key::PINNED_EXCESS, Cents::from_dollars(17_500)).unwrap();
        set(&db, key::PINNED_AT, d).unwrap();

        clear(&db, key::PINNED_EXCESS).unwrap();

        assert_eq!(get(&db, key::PINNED_AT).unwrap(), Some(d));
    }

    /// Every key is written once, here, so a duplicate would mean two
    /// settings silently overwriting each other.
    #[test]
    fn no_two_keys_share_a_name() {
        let mut names = vec![
            key::TAX_RATE.name(),
            key::PAY_PERIODS_PER_YEAR.name(),
            key::WORKBOOK_TODAY.name(),
            key::BIRTH_DATE.name(),
            key::INTL_EQUITY_SHARE.name(),
            key::PLANNING_TARGET.name(),
            key::PLANNING_BUFFER.name(),
            key::PINNED_EXCESS.name(),
            key::PINNED_AT.name(),
            key::PINNED_INVESTMENT.name(),
            key::PINNED_ASKS.name(),
            key::BILL_PAYMENT_CAP.name(),
            key::MOM_AND_DAD_ANNUAL.name(),
            key::GOALS_FLOOR.name(),
            key::BILL_PAYMENT_PCT.name(),
            key::RECURRING_TXN_HORIZON_MONTHS.name(),
        ];
        names.push(crate::gate::PRIORITY.name());
        names.extend(crate::gate::Gate::ALL.iter().map(|g| g.name_key().name()));
        names.extend(crate::gate::Gate::ALL.iter().map(|g| g.key().name()));
        names.extend(
            crate::savings_block::Block::ALL
                .iter()
                .map(|b| b.key().name()),
        );
        names.extend(
            crate::default_source::Source::ALL
                .iter()
                .map(|s| s.key().name()),
        );
        // Only the keys `Line` owns: the two gate-backed lines borrow the
        // gate's key, and counting it twice would report a clash with itself.
        names.extend(crate::plan_line::Line::all(&[]).iter().filter_map(
            |l| match l.destination() {
                crate::plan_line::Destination::Goal(key) => l.owned_goal().map(|_| key.name()),
                crate::plan_line::Destination::Split(_) | crate::plan_line::Destination::Spread => {
                    None
                }
            },
        ));
        let before = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), before, "two settings share a key");
    }

    #[test]
    fn schema_is_applied_at_the_current_version() {
        // The real idempotency test -- that applying the schema twice does
        // not reapply it -- lives in `db::mod::tests`.
        let db = db::open_in_memory().unwrap();
        let version: i64 = db
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, db::SCHEMA_VERSION);
    }
}
