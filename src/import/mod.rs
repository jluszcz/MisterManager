pub mod cell;
pub mod constants;
pub mod ledger;
pub mod savings;

use anyhow::{Context, Result, bail, ensure};
use calamine::{Range, Reader, Xlsx, open_workbook};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

pub type Sheets = Xlsx<BufReader<File>>;

/// calamine's own cell-value type, re-exported under the crate's own name so
/// callers -- inside or outside `import` -- never need to name `calamine`
/// directly.
pub use calamine::Data as CellData;

/// A read sheet range. Re-exported so integration tests -- which compile as
/// separate crates and cannot name `calamine` directly -- can hold one in a
/// helper signature.
pub type SheetRange = Range<CellData>;

pub fn open(path: &Path) -> Result<Sheets> {
    open_workbook(path).with_context(|| format!("opening workbook {}", path.display()))
}

/// Where the import reads its sheets from, so that a test can hand
/// [`import_from`] invented ones: `calamine` reads a workbook and cannot write
/// a fixture.
pub trait Workbook {
    /// The named sheet as it is stored, which [`sheet`] widens to A1.
    fn read(&mut self, name: &str) -> Result<SheetRange>;
}

impl Workbook for Sheets {
    fn read(&mut self, name: &str) -> Result<SheetRange> {
        Ok(self.worksheet_range(name)?)
    }
}

/// A sheet's cells, addressed from A1.
pub fn sheet(sheets: &mut impl Workbook, name: &str) -> Result<SheetRange> {
    sheets
        .read(name)
        .with_context(|| format!("reading sheet {name:?}"))
        .map(from_a1)
}

/// `range` widened to start at A1, still ending at its last used cell.
///
/// `calamine` starts a range at the first used row and column, and `Range::get`
/// and `height` count from there, so an empty first row or column would shift
/// every cell the importer addresses. Its `HeaderRow::Row(0)` option pins the
/// row alone.
fn from_a1(range: SheetRange) -> SheetRange {
    match range.end() {
        Some(end) => range.range((0, 0), end),
        None => range,
    }
}

use crate::archive;
use crate::db::account;
use crate::db::setting::key;
use crate::db::split::{self, Destination, Split};
use crate::db::{self, AccountId, Db, SplitId, bill, goal, setting, split_profile};
use crate::default_source::Source;
use crate::gate;
use crate::rate::BasisPoints;
use chrono::NaiveDate;

/// What a run of [`import_all`] did.
///
/// Two variants because there are two things a run can be, and the caller has
/// to say something different about each. A first import against an empty
/// database cannot read `Savings`: the sheet names its two blocks by position
/// and carries no account code, so the mapping from block to container is the
/// owner's to make on the Accounts screen. Reporting that as a `Full` run
/// with zero goals would be a healthy exit code over a database missing every
/// goal it has.
#[derive(Debug)]
pub enum Report {
    /// The `Savings` containers are not configured, so only `Constants` ran.
    /// The accounts are in the database, waiting to be pointed at the sheet's
    /// two blocks; the next `import` needs no flag, because a run that wrote
    /// no transactions and no goals leaves `has_imported_data` false.
    AccountsOnly {
        accounts: usize,
        splits: Splits,
    },
    Full(Full),
}

#[derive(Debug)]
pub struct Full {
    pub ledger: ledger::Imported,
    pub savings: savings::Imported,
    pub splits: Splits,
    /// The archived accounts this run brought back, because it left them
    /// holding something.
    pub unarchived: Vec<AccountId>,
}

/// What a run did to the owner's splits that they would not expect of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Splits {
    /// Whether a first import left the sheet's percentages unread, because the
    /// list is not the one the sheet has cells for. Never set where imported
    /// data was replaced, since keeping the owner's splits is what that does,
    /// nor by a run that stopped before reaching the percentages.
    pub sheet_skipped: bool,
    /// The names of the splits that landed in a goal before this run and are
    /// withdrawals after it.
    pub now_withdrawals: Vec<String>,
}

/// Import, in dependency order: accounts and settings, then the ledgers, then
/// savings. Runs inside one SQL transaction, so a failure partway through --
/// an unknown account code, half a bill row -- leaves the database exactly as
/// it was before the run, not half-populated.
///
/// **Self-resolving rather than two commands.** `Savings` cannot be read
/// until the owner has said which account each of its two blocks belongs to,
/// and that mapping is not in the workbook. So this looks: with the mapping
/// configured it runs the whole import in one pass, and without it, it writes
/// the accounts and stops, reporting [`Report::AccountsOnly`] for the caller
/// to turn into "go and configure them". The mapping survives every later run,
/// including a `--replace`, so once it is set no import is two steps. A
/// `--replace` run while it is unset clears the data and stops the same way,
/// and the run after it counts as a first import.
///
/// Refuses to import into a database that already holds transactions or
/// goals: re-running an import is not additive, so doing so unconditionally
/// would double every row on a second run with no signal beyond a healthy
/// exit code. Pass `replace: true` to explicitly clear the previously
/// imported tables first.
pub fn import_all(db: &Db, path: &Path, today: NaiveDate, replace: bool) -> Result<Report> {
    import_from(db, &mut open(path)?, today, replace)
}

/// [`import_all`], from a workbook already open.
fn import_from(
    db: &Db,
    sheets: &mut impl Workbook,
    today: NaiveDate,
    replace: bool,
) -> Result<Report> {
    db.transaction(|db| {
        let archived = lift_archived(db)?;
        // Read before the clear, not after: `setting` *is* an imported table,
        // so a `--replace` takes the mapping with it. The accounts it names
        // are not, so what is read here is still true afterwards.
        let containers = savings::containers(db)?;
        let defaults = default_sources(db)?;
        // The Accounts screen's third such setting, carried across for the
        // same reason and with the same tolerance: a stale id reads as unset.
        let investment = setting::get(db, key::INVESTMENT_ACCOUNT)?;
        // And the gates' order, names and switches, which the sheet states
        // nowhere.
        let priority = setting::get(db, gate::PRIORITY)?;
        let gate_names = gate::Names::load(db)?;
        let mut gates_off = Vec::new();
        for gate in gate::Gate::ALL {
            if gate.is_off(db)? {
                gates_off.push(gate);
            }
        }

        // The sheet has a say in the splits only while nothing has been
        // imported, and then only over the list it was written for. Read
        // before the clear, which would make every `--replace` look like a
        // first import.
        let had_data = db::has_imported_data(db)?;
        let sheet_splits = if had_data {
            None
        } else {
            sheet_splits(&split::list(db)?)
        };
        // The clear takes the goals, and each split's link to one with them.
        let landed = goal_splits(db)?;

        if had_data {
            if !replace {
                bail!(
                    "database already holds imported data; pass --replace to overwrite it, \
                     or delete the database file and re-import"
                );
            }
            db::clear_imported_data(db)?;
        }

        constants::import(db, sheets)?;
        // Before the early return below, not after it: a `--replace` that
        // stops after the accounts has cleared `setting` just the same.
        set_default_sources(db, &defaults)?;
        if let Some(id) = investment {
            setting::set(db, key::INVESTMENT_ACCOUNT, id)?;
        }
        gate_names.store(db)?;
        // The switch stays with the gate, as its name does, whichever goal the
        // sheet gives it: coming back on unasked would move a payday's money.
        for gate in gates_off {
            gate.set_off(db, true)?;
        }
        if let Some(priority) = priority {
            setting::set(db, gate::PRIORITY, priority)?;
        }

        let Some(containers) = containers else {
            // What the sheet can name, which is what "imported" means on the
            // line this count goes into. `Constants` carries cash and credit
            // codes and nothing else, so an investment account is one the
            // owner made on the Accounts screen and `account` being in
            // `PRESERVED_TABLES` is what kept it -- counting it here would
            // report it as something this run wrote. Counted before any is
            // archived again, since `list_ledger` leaves those out.
            let accounts = account::list_ledger(db)?.len();
            // Against no goals at all, if the clear ran: every split that had
            // one has lost it, and the next run has no name left to match.
            let now_withdrawals = reconnect(db, landed, None)?;
            restore_archived(db, &archived, today)?;
            return Ok(Report::AccountsOnly {
                accounts,
                splits: Splits {
                    sheet_skipped: false,
                    now_withdrawals,
                },
            });
        };
        savings::set_containers(db, &containers)?;

        planning(db, &sheet(sheets, "Planning")?, sheet_splits)?;

        let ledger = ledger::import(db, sheets)?;
        // Only where it is a withdrawal, which is how the split starts out: a
        // destination is the owner's, and the sheet has no say over one.
        let mut future_housing = None;
        if let Some([id, ..]) = sheet_splits
            && split::get(db, id)?.destination == Destination::Withdrawal
        {
            future_housing = Some(id);
        }
        let savings = savings::import(db, sheets, today, &containers, future_housing)?;
        let now_withdrawals = reconnect(db, landed, Some(containers.buckets.id))?;

        Ok(Report::Full(Full {
            ledger,
            savings,
            splits: Splits {
                sheet_skipped: !had_data && sheet_splits.is_none(),
                now_withdrawals,
            },
            unarchived: restore_archived(db, &archived, today)?,
        }))
    })
}

/// Open every archived account for the length of the import, and say which
/// they were.
///
/// An archived account refuses every write, and the sheet goes on holding its
/// history.
fn lift_archived(db: &Db) -> Result<Vec<AccountId>> {
    let mut lifted = Vec::new();
    for account in account::list(db)?.into_iter().filter(|a| a.archived) {
        account::set_archived(db, account.id, false)?;
        lifted.push(account.id);
    }
    Ok(lifted)
}

/// Archive again what [`lift_archived`] opened, and say which could not be.
///
/// The rows a `--replace` drops may be the ones that emptied the account, and
/// one archived over a balance would leave Net short with nothing to show why.
fn restore_archived(db: &Db, lifted: &[AccountId], today: NaiveDate) -> Result<Vec<AccountId>> {
    let mut left_open = Vec::new();
    for &id in lifted {
        if archive::blockers(db, id, today)?.is_empty() {
            account::set_archived(db, id, true)?;
        } else {
            left_open.push(id);
        }
    }
    Ok(left_open)
}

/// The account each money form's `From` opens on, read before a `--replace`
/// clears `setting`.
///
/// [`savings::containers`]' dance, for its reason: these are the owner's, set
/// on the Accounts screen beside the `Savings` blocks and the interest
/// policy, and the accounts they name are not imported, so what was true
/// before the clear is still true after it. An owner who lost them to a
/// `--replace` would find the screen's other five settings had survived it.
///
/// What differs is the tolerance. A dangling block key is a corrupt database
/// and `containers` says so; a dangling default is the same state as an unset
/// one -- a form opening on the head of its list -- so the ids are carried
/// across without being resolved, and an absent key stays absent.
fn default_sources(db: &Db) -> Result<Vec<(Source, AccountId)>> {
    let mut found = Vec::with_capacity(Source::ALL.len());
    for source in Source::ALL {
        if let Some(id) = setting::get(db, source.key())? {
            found.push((source, id));
        }
    }
    Ok(found)
}

/// Write them back, once `constants::import` has run.
fn set_default_sources(db: &Db, defaults: &[(Source, AccountId)]) -> Result<()> {
    for (source, id) in defaults {
        setting::set(db, source.key(), *id)?;
    }
    Ok(())
}

/// Each split landing in a goal, beside what that goal is called: the one part
/// of a split a `--replace` cannot keep, since it recreates the goals.
fn goal_splits(db: &Db) -> Result<Vec<(Split, String)>> {
    let mut found = Vec::new();
    for split in split::list(db)? {
        if let Destination::Goal(id) = split.destination {
            let goal = goal::get(db, id)?
                .with_context(|| format!("split {} lands in a missing goal {id}", split.id))?;
            found.push((split, goal.name));
        }
    }
    Ok(found)
}

/// Point each of `landed` at the one open goal called what its old one was,
/// and return the names of the splits left as withdrawals.
///
/// Goal names repeat, so two of that name are no better than none: choosing
/// wrongly would send the split's money to the wrong goal without a word.
///
/// Future Housing has a second way back when no goal has the name: the bucket
/// it lands in gets renamed in the workbook, so where the old one was a Down
/// Payment bucket, the one such goal in `buckets` is taken for it.
fn reconnect(
    db: &Db,
    landed: Vec<(Split, String)>,
    buckets: Option<AccountId>,
) -> Result<Vec<String>> {
    let down_payment = |name: &str| name.contains(savings::FUTURE_HOUSING_SUBSTRING);
    let goals = goal::all_with_balances(db)?;
    let mut lost = Vec::new();
    for (split, name) in landed {
        let mut found: Vec<_> = goals.iter().filter(|g| g.goal.name == name).collect();
        if found.is_empty() && split.name == SHEET_SPLITS[0] && down_payment(&name) {
            found = goals
                .iter()
                .filter(|g| {
                    Some(g.goal.container_account_id) == buckets && down_payment(&g.goal.name)
                })
                .collect();
        }
        match found[..] {
            [one] => {
                split::set_destination(db, split.id, Destination::Goal(one.goal.id))?;
            }
            _ => lost.push(split.name),
        }
    }
    Ok(lost)
}

/// The splits the sheet has cells for, in `F25:F27`'s order.
const SHEET_SPLITS: [&str; 3] = ["Future Housing", "Retirement", "Investment"];

/// The splits those cells belong to, in the cells' order, or `None` where the
/// owner's list is anything but those three under the sheet's own names.
fn sheet_splits(splits: &[Split]) -> Option<[SplitId; 3]> {
    if splits.len() != SHEET_SPLITS.len() {
        return None;
    }
    let found = SHEET_SPLITS.map(|name| splits.iter().find(|s| s.name == name).map(|s| s.id));
    match found {
        [Some(fh), Some(rt), Some(inv)] => Some([fh, rt, inv]),
        _ => None,
    }
}

/// `F25:F27` into `ids` in the active split profile, and only that one: the
/// sheet carries one unnamed set, and the owner's other profiles are theirs.
///
/// Merged over what the profile already holds, so a sheet carrying only two
/// of the three leaves the third standing. Each share is checked as its cell
/// is read, and the set once all three are in, since that is what the
/// waterfall will divide. A refused total names the cells that supplied none of
/// it, because the figure to correct may be the profile's. The whole import is
/// one transaction, so a refusal here takes the rest of it with it.
fn splits(db: &Db, ids: [SplitId; 3], cells: [Option<BasisPoints>; 3]) -> Result<()> {
    let profile = split_profile::active(db)?.id;
    let mut kept = Vec::new();
    let mut read = Vec::new();
    for (((id, pct), cell), label) in ids
        .into_iter()
        .zip(cells)
        .zip(["F25", "F26", "F27"])
        .zip(SHEET_SPLITS)
    {
        match pct {
            Some(pct) => {
                crate::plan::check_share(&format!("Planning!{cell} (the {label} split)"), pct)?;
                read.push((id, pct));
            }
            None => kept.push(cell),
        }
    }
    let set: Vec<(String, BasisPoints)> = split::shares(db, profile)?
        .into_iter()
        .map(|(split, held)| {
            let sheet = read.iter().find(|(id, _)| *id == split.id);
            (split.name, sheet.map_or(held, |(_, pct)| *pct))
        })
        .collect();
    crate::plan::check_shares(&set).with_context(|| {
        if kept.is_empty() {
            "Planning!F25:F27".to_string()
        } else {
            format!(
                "Planning!F25:F27 (no percentage in {}, so the active split profile's own \
                 stands there)",
                kept.join(", ")
            )
        }
    })?;
    for (id, pct) in read {
        split::set_share(db, profile, id, pct)?;
    }
    Ok(())
}

/// Sheet `Planning` -> settings and the `bill` table. Cell references are in
/// the comments so the mapping can be checked against the workbook.
///
/// `sheet_splits` is the splits `F25:F27` are read into; without them those
/// cells are not read at all.
fn planning(db: &Db, range: &SheetRange, sheet_splits: Option<[SplitId; 3]>) -> Result<()> {
    let at = |row: usize, col: usize| cell::at(range, row, col);
    // Every cell but `J3:J4` may be blank, and none may be filled with
    // something else: skipped, it would leave its line reading as unconfigured
    // or its split as the profile's.
    let name = |row, col| cell::name("Planning", row, col);
    let cents = |row, col| cell::number_or_blank(&at(row, col), &name(row, col), cell::as_cents);
    let rate = |row, col| cell::number_or_blank(&at(row, col), &name(row, col), cell::as_rate_bp);

    for (row, col, cell, setting_key) in [
        (0, 3, "D1", key::PLANNING_TARGET),
        (10, 9, "J11", key::PLANNING_BUFFER),
        (18, 4, "E19", key::BILL_PAYMENT_CAP),
        (19, 4, "E20", key::MOM_AND_DAD_ANNUAL),
        (23, 4, "E24", key::GOALS_FLOOR),
    ] {
        if let Some(v) = cents(row, col)? {
            crate::plan::check_amount(&format!("Planning!{cell} ({setting_key})"), v)?;
            setting::set(db, setting_key, v)?;
        }
    }

    // The monthly bills, `C7:D12`: C7/C8 are housing, C9:C12 the rest. C6 is
    // the housing subtotal, not a bill, and is recomputed rather than read.
    // Labels are indented in the sheet ("  Mortgage"); `as_text` trims.
    for (rows, category) in [
        (6..=7, bill::Category::Housing),
        (8..=11, bill::Category::Other),
    ] {
        let mut sort = 0;
        for row in rows {
            let label = cell::text_or_blank(&at(row, 2), &name(row, 2))?;
            let amount = cents(row, 3)?;
            match (label, amount) {
                (Some(label), Some(cents)) => {
                    crate::plan::check_amount(&format!("Planning!D{} ({label})", row + 1), cents)?;
                    bill::insert(
                        db,
                        &bill::NewBill {
                            label,
                            cents,
                            category,
                            sort,
                        },
                    )?;
                    sort += 1;
                }
                // Blank in both columns is the end of the block.
                (None, None) => {}
                // A dropped bill inflates the excess the waterfall has left to
                // allocate and skews every downstream transfer instruction, so
                // half a row is an error rather than a skip.
                (label, amount) => bail!(
                    "Planning row {} is half a bill: label {label:?}, amount {amount:?}",
                    row + 1
                ),
            }
        }
    }

    // Fractions, stored as basis points: F19 as a setting.
    if let Some(pct) = rate(18, 5)? {
        crate::plan::check_share("Planning!F19", pct)?;
        setting::set(db, key::BILL_PAYMENT_PCT, pct)?;
    }

    if let Some(ids) = sheet_splits {
        splits(db, ids, [rate(24, 5)?, rate(25, 5)?, rate(26, 5)?])?; // F25:F27
    }

    // And the pin, for the reason the splits are checked at all: `D3`, the
    // sheet's `Excess (Fixed)`, is a hand-typed cell, and what it writes is
    // the figure every line below it is measured against rather than one the
    // waterfall divides.
    if let Some(pinned) = cents(2, 3)? {
        setting::set(db, key::PINNED_EXCESS, pinned)?;
        // A first import clears no settings, so asks frozen by a pin made
        // before it, over none of the sheet's goals, would stand under this one.
        setting::clear(db, key::PINNED_ASKS)?;
        crate::plan::check_pinned_excess(db).context("Planning!D3")?;
    }

    // The sheet carries both equity targets as shares of the whole
    // portfolio. What is stored is the split between them, because the bond
    // target moves with a birthday and these two would go stale beside it.
    let intl = cell::as_rate_bp(&at(2, 9)).context("Planning!J3 is not a rate")?;
    let us = cell::as_rate_bp(&at(3, 9)).context("Planning!J4 is not a rate")?;
    let equity = intl.0 + us.0;
    ensure!(equity > 0, "Planning!J3:J4 leave no equity to split");
    setting::set(
        db,
        key::INTL_EQUITY_SHARE,
        BasisPoints(intl.0 * 10_000 / equity),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{GoalId, SplitProfileId};
    use crate::money::Cents;
    use crate::savings_block::Block;
    use crate::test_support::split_named;
    use calamine::{Cell, CellErrorType};
    use std::collections::HashMap;

    /// A range as calamine builds one from a worksheet's filled cells, so it
    /// starts at the first of them in each direction.
    fn read(cells: &[(u32, u32)]) -> SheetRange {
        Range::from_sparse(
            cells
                .iter()
                .map(|&(row, col)| Cell::new((row, col), filled(row, col)))
                .collect(),
        )
        .unwrap()
    }

    /// A value naming the cell it was put in.
    fn filled(row: u32, col: u32) -> CellData {
        CellData::String(cell::name("Planning", row as usize, col as usize))
    }

    #[test]
    fn a_sheet_with_an_empty_first_row_or_column_is_read_with_every_cell_where_it_was_filled() {
        for (empty, cells) in [
            ("column A", [(0, 3), (2, 9), (6, 2)]),
            ("row 1", [(1, 0), (2, 9), (6, 2)]),
            ("row 1 and column A", [(1, 3), (2, 9), (6, 2)]),
        ] {
            let range = from_a1(read(&cells));

            assert_eq!(range.start(), Some((0, 0)), "{empty} empty");
            assert_eq!(range.end(), Some((6, 9)), "{empty} empty");
            assert_eq!(range.height(), 7, "{empty} empty");
            for row in 0..7 {
                for col in 0..10 {
                    let expected = if cells.contains(&(row, col)) {
                        filled(row, col)
                    } else {
                        CellData::Empty
                    };
                    assert_eq!(
                        cell::at(&range, row as usize, col as usize),
                        expected,
                        "{} with {empty} empty",
                        cell::name("Planning", row as usize, col as usize)
                    );
                }
            }
        }
    }

    #[test]
    fn a_sheet_already_starting_at_a1_is_read_unchanged() {
        let range = read(&[(0, 0), (2, 9), (6, 2)]);

        assert_eq!(from_a1(range.clone()), range);
    }

    #[test]
    fn a_sheet_with_nothing_in_it_is_read_as_an_empty_range() {
        let range = from_a1(read(&[]));

        assert!(range.is_empty());
        assert_eq!(range.height(), 0);
        assert_eq!(cell::at(&range, 0, 0), CellData::Empty);
    }

    /// What a profile gives each split, in list order.
    fn shares(db: &Db, profile: SplitProfileId) -> Vec<i64> {
        let shares = split::shares(db, profile).unwrap();
        shares.into_iter().map(|(_, share)| share.0).collect()
    }

    /// [`super::splits`] over the list every database starts with.
    fn splits(db: &Db, cells: [Option<BasisPoints>; 3]) -> Result<()> {
        super::splits(db, original_splits(db), cells)
    }

    /// [`super::planning`] as a first import over that list runs it.
    fn planning(db: &Db, range: &SheetRange) -> Result<()> {
        super::planning(db, range, Some(original_splits(db)))
    }

    fn original_splits(db: &Db) -> [SplitId; 3] {
        sheet_splits(&split::list(db).unwrap()).expect("the list is the starting one")
    }

    #[test]
    fn the_sheets_splits_land_in_the_active_profile_and_leave_the_others_alone() {
        let db = db::open_in_memory().unwrap();
        let first = split_profile::active(&db).unwrap().id;
        let maxed = split_profile::insert(&db, "Maxed").unwrap();
        for (split, share) in split::list(&db).unwrap().iter().zip([1_000, 4_000, 2_000]) {
            split::set_share(&db, maxed, split.id, BasisPoints(share)).unwrap();
        }
        split_profile::set_active(&db, maxed).unwrap();

        splits(
            &db,
            [Some(BasisPoints(2_500)), Some(BasisPoints(1_500)), None],
        )
        .unwrap();

        assert_eq!(
            shares(&db, maxed),
            [2_500, 1_500, 2_000],
            "a cell the sheet leaves blank keeps the profile's own share"
        );
        assert_eq!(shares(&db, first), [3_000, 2_000, 1_000]);
    }

    #[test]
    fn a_sheet_set_over_one_hundred_is_refused_and_writes_nothing() {
        let db = db::open_in_memory().unwrap();
        let err = splits(
            &db,
            [
                Some(BasisPoints(6_000)),
                Some(BasisPoints(3_000)),
                Some(BasisPoints(3_000)),
            ],
        )
        .unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("120"), "{err}");
        assert_eq!(
            shares(&db, split_profile::active(&db).unwrap().id),
            [3_000, 2_000, 1_000]
        );
    }

    /// A `Planning` sheet holding the two equity cells the import requires and
    /// whatever `cells` adds to them.
    fn planning_sheet(cells: &[(u32, u32, CellData)]) -> SheetRange {
        let mut range = Range::new((0, 0), (40, 12));
        range.set_value((2, 9), CellData::Float(0.3)); // J3
        range.set_value((3, 9), CellData::Float(0.6)); // J4
        for (row, col, value) in cells {
            range.set_value((*row, *col), value.clone());
        }
        range
    }

    #[test]
    fn a_negative_planning_amount_in_the_sheet_is_refused_naming_its_cell() {
        for (row, col, cell) in [
            (0, 3, "D1"),
            (10, 9, "J11"),
            (18, 4, "E19"),
            (19, 4, "E20"),
            (23, 4, "E24"),
        ] {
            let db = db::open_in_memory().unwrap();
            let sheet = planning_sheet(&[(row, col, CellData::Float(-1_200.0))]);

            let Err(err) = planning(&db, &sheet) else {
                panic!("Planning!{cell} was imported negative");
            };

            let err = err.to_string();
            assert!(err.contains(&format!("Planning!{cell}")), "{err}");
            assert!(err.contains("-1,200.00"), "{err}");
        }
    }

    /// Rows of both categories, since the two blocks are scanned apart.
    #[test]
    fn a_negative_bill_in_the_sheet_is_refused_naming_its_cell_and_label() {
        for (row, cell, label) in [(6, "D7", "Mortgage"), (8, "D9", "Coworking")] {
            let db = db::open_in_memory().unwrap();
            let sheet = planning_sheet(&[
                (row, 2, CellData::String(label.to_string())),
                (row, 3, CellData::Int(-1_200)),
            ]);

            let Err(err) = planning(&db, &sheet) else {
                panic!("Planning!{cell} was imported negative");
            };

            let err = err.to_string();
            assert!(err.contains(&format!("Planning!{cell}")), "{err}");
            assert!(err.contains(label), "{err}");
            assert!(err.contains("-1,200.00"), "{err}");
        }
    }

    #[test]
    fn a_negative_bill_payment_share_in_the_sheet_is_refused_naming_its_cell() {
        let db = db::open_in_memory().unwrap();
        let sheet = planning_sheet(&[(18, 5, CellData::Float(-0.4))]);

        let err = planning(&db, &sheet).unwrap_err().to_string();

        assert!(
            err.contains("Planning!F19") && err.contains("-40%"),
            "{err}"
        );
    }

    #[test]
    fn a_split_outside_a_hundred_percent_in_the_sheet_is_refused_naming_its_cell() {
        for (row, cell, label) in [
            (24, "F25", "Future Housing"),
            (25, "F26", "Retirement"),
            (26, "F27", "Investment"),
        ] {
            for (share, figure) in [(-0.05, "-5%"), (1.5, "150%")] {
                let db = db::open_in_memory().unwrap();
                let sheet = planning_sheet(&[(row, 5, CellData::Float(share))]);

                let Err(err) = planning(&db, &sheet) else {
                    panic!("a {label} split of {figure} was imported");
                };

                let err = format!("{err:#}");
                assert!(err.contains(&format!("Planning!{cell} ")), "{err}");
                assert!(err.contains(label), "{err}");
                assert!(err.contains(figure), "{err}");
            }
        }
    }

    /// No one cell is at fault for a total, so the three are named together.
    #[test]
    fn splits_totalling_over_one_hundred_in_the_sheet_are_refused_naming_their_range() {
        let db = db::open_in_memory().unwrap();
        let sheet = planning_sheet(&[
            (24, 5, CellData::Float(0.6)),
            (25, 5, CellData::Float(0.3)),
            (26, 5, CellData::Float(0.3)),
        ]);

        let err = format!("{:#}", planning(&db, &sheet).unwrap_err());

        assert!(err.contains("Planning!F25:F27"), "{err}");
        assert!(err.contains("120%"), "{err}");
        assert!(!err.contains("active split profile"), "{err}");
    }

    /// The fixture's 80 fits on its own; the seeded profile's 20 and 10 are
    /// what take it over, and the sheet states neither.
    #[test]
    fn a_total_reached_with_the_profiles_own_shares_says_which_cells_did_not_supply_them() {
        let db = db::open_in_memory().unwrap();
        let sheet = planning_sheet(&[(24, 5, CellData::Float(0.8))]);

        let err = format!("{:#}", planning(&db, &sheet).unwrap_err());

        assert!(err.contains("110%"), "{err}");
        assert!(
            err.contains("no percentage in F26, F27, so the active split profile's own"),
            "{err}"
        );
    }

    /// Both of `plan::check_pinned_excess`'s bounds, since neither names where
    /// the figure came from.
    #[test]
    fn a_pinned_excess_the_waterfall_cannot_run_off_is_refused_naming_its_cell() {
        for (pinned, figure) in [(-1_200.0, "-1,200.00"), (1_200.5, "1,200.50")] {
            let db = db::open_in_memory().unwrap();
            let sheet = planning_sheet(&[(2, 3, CellData::Float(pinned))]);

            let Err(err) = planning(&db, &sheet) else {
                panic!("a pinned excess of {figure} was imported");
            };

            let err = format!("{err:#}");
            assert!(err.contains("Planning!D3"), "{err}");
            assert!(err.contains(figure), "{err}");
        }
    }

    #[test]
    fn planning_amounts_of_zero_in_the_sheet_are_imported() {
        let db = db::open_in_memory().unwrap();
        let zero = CellData::Int(0);
        planning(
            &db,
            &planning_sheet(&[
                (0, 3, zero.clone()),
                (10, 9, zero.clone()),
                (18, 4, zero.clone()),
                (18, 5, zero.clone()),
                (19, 4, zero.clone()),
                (23, 4, zero.clone()),
                (6, 2, CellData::String("HOA".to_string())),
                (6, 3, zero),
            ]),
        )
        .unwrap();

        for key in [
            key::PLANNING_TARGET,
            key::PLANNING_BUFFER,
            key::BILL_PAYMENT_CAP,
            key::MOM_AND_DAD_ANNUAL,
            key::GOALS_FLOOR,
        ] {
            assert_eq!(setting::get(&db, key).unwrap(), Some(Cents::ZERO), "{key}");
        }
        assert_eq!(
            setting::get(&db, key::BILL_PAYMENT_PCT).unwrap(),
            Some(BasisPoints::ZERO)
        );
        assert_eq!(
            bill::amounts(&db, bill::Category::Housing).unwrap(),
            [Cents::ZERO]
        );
    }

    /// Every `Planning` cell the import reads as a number and allows to be
    /// blank, the bills' amounts aside.
    const OPTIONAL_CELLS: [(u32, u32, &str); 10] = [
        (0, 3, "D1"),
        (2, 3, "D3"),
        (10, 9, "J11"),
        (18, 4, "E19"),
        (18, 5, "F19"),
        (19, 4, "E20"),
        (23, 4, "E24"),
        (24, 5, "F25"),
        (25, 5, "F26"),
        (26, 5, "F27"),
    ];

    /// What a cell can hold that is neither a number nor blank, beside how the
    /// refusal shows it.
    fn not_numbers() -> [(CellData, &'static str); 2] {
        [
            (CellData::String("30%".to_string()), "\"30%\""),
            (CellData::Error(CellErrorType::Ref), "#REF!"),
        ]
    }

    /// The last two are what a formula returning `""` and a stray space leave.
    fn blanks() -> [CellData; 3] {
        [
            CellData::Empty,
            CellData::String(String::new()),
            CellData::String("  ".to_string()),
        ]
    }

    #[test]
    fn a_planning_cell_that_is_filled_but_not_a_number_is_refused_naming_it_and_what_it_holds() {
        for (row, col, cell) in OPTIONAL_CELLS {
            for (value, shown) in not_numbers() {
                let db = db::open_in_memory().unwrap();

                let Err(err) = planning(&db, &planning_sheet(&[(row, col, value)])) else {
                    panic!("Planning!{cell} holding {shown} was skipped as though blank");
                };

                assert_eq!(
                    format!("{err:#}"),
                    format!("Planning!{cell} is not a number: {shown}")
                );
            }
        }
    }

    #[test]
    fn a_pin_from_the_sheet_drops_the_asks_an_earlier_pin_froze() {
        let db = db::open_in_memory().unwrap();
        crate::plan::pin(&db, Cents::ZERO, crate::test_support::day(2026, 8, 12)).unwrap();
        assert_eq!(
            setting::get(&db, key::PINNED_ASKS).unwrap(),
            Some(Cents::ZERO)
        );

        planning(&db, &planning_sheet(&[(2, 3, CellData::Float(1_200.0))])).unwrap();

        assert_eq!(
            setting::get(&db, key::PINNED_EXCESS).unwrap(),
            Some(Cents::from_dollars(1_200))
        );
        assert_eq!(setting::get(&db, key::PINNED_ASKS).unwrap(), None);
    }

    #[test]
    fn a_blank_planning_cell_is_accepted_and_leaves_what_it_would_have_set_alone() {
        for blank in blanks() {
            let db = db::open_in_memory().unwrap();
            let active = split_profile::active(&db).unwrap().id;
            let kept = shares(&db, active);
            let cells = OPTIONAL_CELLS.map(|(row, col, _)| (row, col, blank.clone()));

            planning(&db, &planning_sheet(&cells)).unwrap();

            for key in [
                key::PLANNING_TARGET,
                key::PINNED_EXCESS,
                key::PLANNING_BUFFER,
                key::BILL_PAYMENT_CAP,
                key::MOM_AND_DAD_ANNUAL,
                key::GOALS_FLOOR,
            ] {
                assert_eq!(
                    setting::get(&db, key).unwrap(),
                    None,
                    "{key} from {blank:?}"
                );
            }
            assert_eq!(setting::get(&db, key::BILL_PAYMENT_PCT).unwrap(), None);
            assert_eq!(shares(&db, active), kept);
        }
    }

    /// With a label and without one: a row nobody labelled still states an
    /// amount, and dropping it would inflate the excess just the same.
    #[test]
    fn a_bill_amount_that_is_not_a_number_is_refused_whether_or_not_its_row_has_a_label() {
        for (row, cell) in (6..=11).zip(["D7", "D8", "D9", "D10", "D11", "D12"]) {
            for label in [CellData::String("HOA".to_string()), CellData::Empty] {
                for (value, shown) in not_numbers() {
                    let db = db::open_in_memory().unwrap();
                    let sheet = planning_sheet(&[(row, 2, label.clone()), (row, 3, value)]);

                    let Err(err) = planning(&db, &sheet) else {
                        panic!("Planning!{cell} holding {shown} beside {label:?} was skipped");
                    };

                    assert_eq!(
                        format!("{err:#}"),
                        format!("Planning!{cell} is not a number: {shown}")
                    );
                }
            }
        }
    }

    #[test]
    fn a_bill_row_blank_in_both_columns_is_skipped_and_a_label_beside_a_blank_is_half_a_bill() {
        for blank in blanks() {
            let db = db::open_in_memory().unwrap();
            planning(
                &db,
                &planning_sheet(&[(6, 2, blank.clone()), (6, 3, blank.clone())]),
            )
            .unwrap();
            assert!(
                bill::amounts(&db, bill::Category::Housing)
                    .unwrap()
                    .is_empty()
            );

            let half =
                planning_sheet(&[(6, 2, CellData::String("HOA".to_string())), (6, 3, blank)]);
            let err = planning(&db, &half).unwrap_err().to_string();
            assert!(err.contains("Planning row 7 is half a bill"), "{err}");
        }
    }

    #[test]
    fn a_bill_label_that_is_filled_but_not_text_is_refused_whatever_its_amount() {
        for (row, cell) in (6..=11).zip(["C7", "C8", "C9", "C10", "C11", "C12"]) {
            for (label, shown) in [
                (CellData::Float(2026.0), "2026"),
                (CellData::Error(CellErrorType::Ref), "#REF!"),
            ] {
                for amount in [CellData::Empty, CellData::Float(100.0)] {
                    let db = db::open_in_memory().unwrap();
                    let sheet = planning_sheet(&[(row, 2, label.clone()), (row, 3, amount)]);

                    let Err(err) = planning(&db, &sheet) else {
                        panic!("Planning!{cell} holding {shown} was skipped as though blank");
                    };

                    assert_eq!(
                        format!("{err:#}"),
                        format!("Planning!{cell} is not text: {shown}")
                    );
                }
            }
        }
    }

    /// `CHK` in use, and `CC1` archived with nothing in it.
    fn with_an_archived_card() -> (Db, AccountId) {
        let db = db::open_in_memory().unwrap();
        account::insert(&db, "CHK", "Everyday", account::Kind::Cash, 0, None).unwrap();
        let card = account::insert(&db, "CC1", "Card One", account::Kind::Credit, 0, None).unwrap();
        account::set_archived(&db, card, true).unwrap();
        (db, card)
    }

    fn charge(db: &Db, account_id: AccountId, date: NaiveDate, cents: i64) {
        db::txn::insert(
            db,
            &db::txn::NewTxn {
                date,
                cents: Cents(cents),
                account_id,
                description: "row".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
    }

    /// The sheet holds an archived account's history, so its rows have to go
    /// in, and an account they leave empty goes back to being archived.
    #[test]
    fn an_archived_account_takes_its_old_rows_and_stays_archived() {
        let (db, card) = with_an_archived_card();
        let today = crate::test_support::day(2026, 8, 12);

        let lifted = lift_archived(&db).unwrap();
        assert_eq!(lifted, [card]);
        charge(&db, card, crate::test_support::day(2026, 1, 1), 500);
        charge(&db, card, crate::test_support::day(2026, 2, 1), -500);

        assert!(restore_archived(&db, &lifted, today).unwrap().is_empty());
        assert!(account::get(&db, card).unwrap().archived);
    }

    /// Left archived, its balance would be missing from Net.
    #[test]
    fn an_archived_account_the_import_gives_a_balance_comes_back() {
        let (db, card) = with_an_archived_card();
        let today = crate::test_support::day(2026, 8, 12);

        let lifted = lift_archived(&db).unwrap();
        charge(&db, card, crate::test_support::day(2026, 1, 1), 500);

        assert_eq!(restore_archived(&db, &lifted, today).unwrap(), [card]);
        assert!(!account::get(&db, card).unwrap().archived);
    }

    /// A workbook of invented sheets.
    impl Workbook for HashMap<&'static str, SheetRange> {
        fn read(&mut self, name: &str) -> Result<SheetRange> {
            self.get(name).cloned().context("no such sheet")
        }
    }

    /// The percentages every fixture sheet below carries, unlike any a fresh
    /// database starts with.
    const SHEET_SHARES: [i64; 3] = [4_000, 500, 2_500];

    /// A whole workbook, whose `Savings` sheet holds `goals` in the goal block
    /// and `buckets` in the bucket block, each at a balance of 100.
    fn workbook(goals: &[&str], buckets: &[&str]) -> HashMap<&'static str, SheetRange> {
        let text = |s: &str| CellData::String(s.to_string());
        let mut constants = Range::new((0, 0), (3, 10));
        for (row, code) in (1..).zip(["CHK", "SAV", "BKR"]) {
            constants.set_value((row, 0), text(code));
        }
        constants.set_value((1, 4), CellData::Float(0.07)); // E2
        constants.set_value((1, 6), CellData::Int(26)); // G2

        let mut savings = Range::new((0, 0), (20, 16));
        for (names, first) in [(goals, 0), (buckets, 8)] {
            for (row, name) in (5..).zip(names) {
                savings.set_value((row, first), text(name));
                savings.set_value((row, first + 1), CellData::Int(100));
                savings.set_value((row, first + 2), CellData::Int(1_000));
            }
        }

        let shares: Vec<_> = (24..)
            .zip(SHEET_SHARES)
            .map(|(row, bp)| (row, 5, CellData::Float(bp as f64 / 10_000.0)))
            .collect();
        HashMap::from([
            ("Constants", constants),
            ("Planning", planning_sheet(&shares)),
            ("Cash", Range::new((0, 0), (1, 3))),
            ("Credit", Range::new((0, 0), (1, 3))),
            ("Savings", savings),
        ])
    }

    fn import_into(db: &Db, goals: &[&str], buckets: &[&str], replace: bool) -> Result<Report> {
        let today = crate::test_support::day(2026, 8, 12);
        import_from(db, &mut workbook(goals, buckets), today, replace)
    }

    /// What a run that reached the `Savings` sheet did to the splits.
    fn full(db: &Db, goals: &[&str], buckets: &[&str], replace: bool) -> Splits {
        match import_into(db, goals, buckets, replace).unwrap() {
            Report::Full(report) => report.splits,
            Report::AccountsOnly { .. } => panic!("the containers were not configured"),
        }
    }

    /// The first of the two runs a first import takes, and the owner's answer
    /// to it.
    fn accounts_imported(db: &Db) -> Splits {
        let Report::AccountsOnly { splits, .. } = import_into(db, &[], &[], false).unwrap() else {
            panic!("an unconfigured database imported Savings");
        };
        configure_containers(db);
        splits
    }

    fn configure_containers(db: &Db) {
        let container = |code| {
            let found = account::by_code(db, code, account::Kind::Cash).unwrap();
            found.unwrap().id
        };
        setting::set(db, Block::Goals.key(), container("SAV")).unwrap();
        setting::set(db, Block::Buckets.key(), container("BKR")).unwrap();
    }

    /// A database one whole import has gone into, from a sheet with `goals`
    /// and `buckets`.
    fn imported(goals: &[&str], buckets: &[&str]) -> Db {
        let db = db::open_in_memory().unwrap();
        accounts_imported(&db);
        full(&db, goals, buckets, false);
        db
    }

    /// The one open goal of that name.
    fn goal_named(db: &Db, name: &str) -> GoalId {
        let mut goals = goal::all_with_balances(db).unwrap();
        goals.retain(|g| g.goal.name == name);
        assert_eq!(goals.len(), 1, "goals called {name}");
        goals[0].goal.id
    }

    fn destination(db: &Db, split: &str) -> Destination {
        split::get(db, split_named(db, split)).unwrap().destination
    }

    fn set_destination(db: &Db, split: &str, to: Destination) {
        split::set_destination(db, split_named(db, split), to).unwrap();
    }

    fn active_shares(db: &Db) -> Vec<i64> {
        shares(db, split_profile::active(db).unwrap().id)
    }

    fn names(db: &Db) -> Vec<String> {
        let splits = split::list(db).unwrap().into_iter();
        splits.map(|s| s.name).collect()
    }

    #[test]
    fn a_first_import_fills_the_three_original_splits_and_points_future_housing() {
        let db = db::open_in_memory().unwrap();
        // The order is the owner's, and moves no cell to another split.
        split::reorder(&db, split_named(&db, "Investment"), 0).unwrap();

        assert_eq!(accounts_imported(&db), Splits::default());
        let splits = full(&db, &["Vacation"], &["Home Down Payment"], false);

        assert_eq!(splits, Splits::default());
        assert_eq!(names(&db), ["Investment", "Future Housing", "Retirement"]);
        assert_eq!(active_shares(&db), [2_500, 4_000, 500]);
        assert_eq!(
            destination(&db, "Future Housing"),
            Destination::Goal(goal_named(&db, "Home Down Payment"))
        );
        assert_eq!(destination(&db, "Retirement"), Destination::Withdrawal);
    }

    /// One renamed, one gone, one more than the sheet knows of, and none.
    #[test]
    fn a_first_import_over_a_customized_list_keeps_it_and_says_the_sheet_was_skipped() {
        type Customize = fn(&Db);
        let customized: [Customize; 4] = [
            |db| split::rename(db, split_named(db, "Retirement"), "Boat").unwrap(),
            |db| split::delete(db, split_named(db, "Retirement")).unwrap(),
            |db| {
                split::insert(db, "Boat").unwrap();
            },
            |db| {
                for split in split::list(db).unwrap() {
                    split::delete(db, split.id).unwrap();
                }
            },
        ];
        for customize in customized {
            let db = db::open_in_memory().unwrap();
            customize(&db);
            let profile = split_profile::active(&db).unwrap().id;
            let before = split::shares(&db, profile).unwrap();

            assert_eq!(
                accounts_imported(&db),
                Splits::default(),
                "the percentages are not reached by the run that stops early"
            );
            let splits = full(&db, &[], &["Home Down Payment"], false);

            let skipped = Splits {
                sheet_skipped: true,
                now_withdrawals: Vec::new(),
            };
            assert_eq!(splits, skipped, "{before:?}");
            // Destinations included, so nothing was pointed at the bucket.
            assert_eq!(split::shares(&db, profile).unwrap(), before);
        }
    }

    #[test]
    fn a_replace_keeps_a_deleted_retirement_deleted_and_every_share() {
        let db = imported(&[], &["Home Down Payment"]);
        let active = split_profile::active(&db).unwrap().id;
        let maxed = split_profile::insert(&db, "Maxed").unwrap();
        split::delete(&db, split_named(&db, "Retirement")).unwrap();
        for (profile, share) in [(active, 1_050), (maxed, 6_000)] {
            split::set_share(
                &db,
                profile,
                split_named(&db, "Investment"),
                BasisPoints(share),
            )
            .unwrap();
        }
        let before = [active, maxed].map(|p| shares(&db, p));

        let splits = full(&db, &[], &["Home Down Payment"], true);

        assert_eq!(splits, Splits::default());
        assert_eq!(names(&db), ["Future Housing", "Investment"]);
        assert_eq!([active, maxed].map(|p| shares(&db, p)), before);
    }

    /// The sheet's own names are no invitation to read it again.
    #[test]
    fn a_replace_over_the_three_original_splits_reads_neither_their_shares_nor_their_goal() {
        let db = imported(&[], &["Home Down Payment"]);
        for (split, share) in split::list(&db).unwrap().iter().zip([1_000, 1_500, 2_000]) {
            let profile = split_profile::active(&db).unwrap().id;
            split::set_share(&db, profile, split.id, BasisPoints(share)).unwrap();
        }
        set_destination(&db, "Future Housing", Destination::Withdrawal);

        // Two, which a first import refuses as ambiguous.
        let buckets = ["Home Down Payment", "Boat Down Payment"];
        let splits = full(&db, &[], &buckets, true);

        assert_eq!(splits, Splits::default());
        assert_eq!(active_shares(&db), [1_000, 1_500, 2_000]);
        assert_eq!(destination(&db, "Future Housing"), Destination::Withdrawal);
    }

    #[test]
    fn a_replace_reconnects_a_split_to_the_one_new_goal_with_the_old_ones_name() {
        let db = imported(&["Vacation"], &["Home Down Payment"]);
        let old = goal_named(&db, "Vacation");
        set_destination(&db, "Retirement", Destination::Goal(old));

        // Ahead of it, so that the new goal cannot take the old one's id, and
        // one whose name only contains the old one's.
        let goals = ["Boat", "Vacation Fund", "Vacation"];
        let splits = full(&db, &goals, &["Home Down Payment"], true);

        assert_eq!(splits, Splits::default());
        let new = goal_named(&db, "Vacation");
        assert_ne!(new, old);
        assert_eq!(destination(&db, "Retirement"), Destination::Goal(new));
        assert_eq!(
            destination(&db, "Future Housing"),
            Destination::Goal(goal_named(&db, "Home Down Payment"))
        );
    }

    #[test]
    fn a_replace_reconnects_a_split_whose_old_goal_was_closed() {
        let db = imported(&["Vacation"], &[]);
        let old = goal_named(&db, "Vacation");
        set_destination(&db, "Retirement", Destination::Goal(old));
        goal::close(&db, old).unwrap();

        assert_eq!(full(&db, &["Vacation"], &[], true), Splits::default());

        let new = goal_named(&db, "Vacation");
        assert_eq!(destination(&db, "Retirement"), Destination::Goal(new));
    }

    /// One in each block, since a name can repeat across containers too.
    #[test]
    fn a_replace_with_two_goals_of_that_name_makes_the_split_a_withdrawal_and_names_it() {
        for (goals, buckets) in [
            (vec!["Vacation", "Vacation"], vec![]),
            (vec!["Vacation"], vec!["Vacation"]),
        ] {
            let db = imported(&["Vacation"], &[]);
            let old = goal_named(&db, "Vacation");
            set_destination(&db, "Retirement", Destination::Goal(old));

            let splits = full(&db, &goals, &buckets, true);

            assert_eq!(splits.now_withdrawals, ["Retirement"]);
            assert!(!splits.sheet_skipped);
            assert_eq!(destination(&db, "Retirement"), Destination::Withdrawal);
        }
    }

    #[test]
    fn a_replace_without_the_old_goal_makes_its_split_a_withdrawal_and_names_it() {
        let db = imported(&["Vacation"], &["Home Down Payment"]);

        let splits = full(&db, &["Vacation"], &["home down payment"], true);

        assert_eq!(splits.now_withdrawals, ["Future Housing"]);
        assert_eq!(destination(&db, "Future Housing"), Destination::Withdrawal);
    }

    #[test]
    fn a_replace_follows_future_housing_to_a_down_payment_bucket_renamed_in_the_sheet() {
        let db = imported(&[], &["Home Down Payment"]);
        split::delete(&db, split_named(&db, "Retirement")).unwrap();

        // The goal block's is no candidate, as at a first import.
        let splits = full(&db, &["Boat Down Payment"], &["Down Payment (House)"], true);

        assert_eq!(splits, Splits::default());
        assert_eq!(
            destination(&db, "Future Housing"),
            Destination::Goal(goal_named(&db, "Down Payment (House)"))
        );
    }

    #[test]
    fn a_replace_with_two_renamed_down_payment_buckets_leaves_future_housing_a_withdrawal() {
        let db = imported(&[], &["Home Down Payment"]);

        let buckets = ["Down Payment (House)", "Down Payment (Boat)"];
        let splits = full(&db, &[], &buckets, true);

        assert_eq!(splits.now_withdrawals, ["Future Housing"]);
        assert_eq!(destination(&db, "Future Housing"), Destination::Withdrawal);
    }

    /// Only a split that landed in a Down Payment bucket is taken to another,
    /// and only Future Housing.
    #[test]
    fn a_replace_sends_no_other_lost_split_to_the_down_payment_bucket() {
        let db = imported(&["Vacation"], &["Home Down Payment"]);
        let home = Destination::Goal(goal_named(&db, "Home Down Payment"));
        let vacation = Destination::Goal(goal_named(&db, "Vacation"));
        set_destination(&db, "Future Housing", vacation);
        set_destination(&db, "Retirement", home);

        let splits = full(&db, &[], &["Down Payment (House)"], true);

        assert_eq!(splits.now_withdrawals, ["Future Housing", "Retirement"]);
        for split in ["Future Housing", "Retirement"] {
            assert_eq!(destination(&db, split), Destination::Withdrawal);
        }
    }

    #[test]
    fn a_replace_stopped_after_the_accounts_finds_future_housings_bucket_on_the_next_run() {
        let db = imported(&[], &["Home Down Payment"]);
        for block in Block::ALL {
            setting::clear(&db, block.key()).unwrap();
        }
        import_into(&db, &[], &["Down Payment (House)"], true).unwrap();
        configure_containers(&db);

        full(&db, &[], &["Down Payment (House)"], false);

        assert_eq!(
            destination(&db, "Future Housing"),
            Destination::Goal(goal_named(&db, "Down Payment (House)"))
        );
    }

    /// The containers can be unset again on the Accounts screen, and the clear
    /// has taken the goals by the time the run stops.
    #[test]
    fn a_replace_that_stops_after_the_accounts_names_the_splits_it_left_without_a_goal() {
        let db = imported(&[], &["Home Down Payment"]);
        for block in Block::ALL {
            setting::clear(&db, block.key()).unwrap();
        }

        let report = import_into(&db, &[], &["Home Down Payment"], true).unwrap();

        let Report::AccountsOnly { splits, .. } = report else {
            panic!("an unconfigured database imported Savings");
        };
        assert_eq!(splits.now_withdrawals, ["Future Housing"]);
        assert!(!splits.sheet_skipped);
    }

    #[test]
    fn a_replace_with_nothing_imported_reads_the_sheets_splits() {
        let db = db::open_in_memory().unwrap();
        accounts_imported(&db);

        let splits = full(&db, &[], &["Home Down Payment"], true);

        assert_eq!(splits, Splits::default());
        assert_eq!(active_shares(&db), SHEET_SHARES);
        assert_eq!(
            destination(&db, "Future Housing"),
            Destination::Goal(goal_named(&db, "Home Down Payment"))
        );
    }

    #[test]
    fn a_replace_keeps_account_destinations_and_the_fund_source() {
        let db = imported(&["Vacation"], &[]);
        let savings = account::by_code(&db, "SAV", account::Kind::Cash).unwrap();
        let savings = Destination::Account(savings.unwrap().id);
        set_destination(&db, "Investment", savings);
        let source = split_named(&db, "Retirement");
        split::set_fund_source(&db, Some(source)).unwrap();

        let splits = full(&db, &["Vacation"], &["Home Down Payment"], true);

        assert_eq!(splits, Splits::default());
        assert_eq!(destination(&db, "Investment"), savings);
        assert_eq!(split::fund_source(&db).unwrap(), Some(source));
        assert_eq!(
            destination(&db, "Future Housing"),
            Destination::Withdrawal,
            "a withdrawal stays one, unlisted"
        );
    }

    /// The second sheet has two matching buckets, which are ambiguous only to
    /// a split that is to be pointed at one.
    #[test]
    fn a_first_import_leaves_future_housing_in_the_account_the_owner_chose() {
        for buckets in [
            vec!["Home Down Payment"],
            vec!["Home Down Payment", "Boat Down Payment"],
        ] {
            let db = imported(&[], &["Home Down Payment"]);
            let savings = account::by_code(&db, "SAV", account::Kind::Cash).unwrap();
            let savings = Destination::Account(savings.unwrap().id);
            set_destination(&db, "Future Housing", savings);
            for block in Block::ALL {
                setting::clear(&db, block.key()).unwrap();
            }
            let report = import_into(&db, &[], &buckets, true).unwrap();
            assert!(matches!(report, Report::AccountsOnly { .. }), "{report:?}");
            configure_containers(&db);

            assert_eq!(full(&db, &[], &buckets, false), Splits::default());

            assert_eq!(destination(&db, "Future Housing"), savings);
            assert_eq!(active_shares(&db), SHEET_SHARES, "still a first import");
        }
    }

    #[test]
    fn a_first_import_with_two_down_payment_buckets_is_refused_for_future_housing() {
        let db = db::open_in_memory().unwrap();
        accounts_imported(&db);

        let buckets = ["Home Down Payment", "Boat Down Payment"];
        let err = import_into(&db, &[], &buckets, false).unwrap_err();

        let text = format!("{err:#}");
        assert!(text.contains("Future Housing"), "{text}");
        assert!(text.contains("ambiguous"), "{text}");
        assert_eq!(destination(&db, "Future Housing"), Destination::Withdrawal);
        assert!(!db::has_imported_data(&db).unwrap());
    }

    #[test]
    fn a_first_import_refused_over_its_splits_total_writes_nothing() {
        let db = db::open_in_memory().unwrap();
        accounts_imported(&db);
        let mut sheets = workbook(&["Vacation"], &[]);
        let over = planning_sheet(&[(24, 5, CellData::Float(0.8))]);
        sheets.insert("Planning", over);

        let today = crate::test_support::day(2026, 8, 12);
        let err = import_from(&db, &mut sheets, today, false).unwrap_err();

        assert!(format!("{err:#}").contains("Planning!F25:F27"), "{err:#}");
        assert_eq!(active_shares(&db), [3_000, 2_000, 1_000]);
        assert!(!db::has_imported_data(&db).unwrap());
    }

    /// The accounts, ledgers, goals, bills and splits `db` holds, and a few of
    /// its settings, in a form two readings of it can be compared by.
    fn contents(db: &Db) -> Vec<String> {
        let mut held = Vec::new();
        for account in account::list(db).unwrap() {
            held.push(format!("{account:?}"));
        }
        for kind in [account::Kind::Cash, account::Kind::Credit] {
            let filter = db::txn::Filter {
                kind,
                account_id: None,
                from: crate::test_support::day(1800, 1, 1),
                to: crate::test_support::day(2100, 1, 1),
            };
            held.push(format!("{:?}", db::txn::list(db, &filter).unwrap()));
        }
        for goal in goal::all_with_balances(db).unwrap() {
            held.push(format!("{goal:?}"));
        }
        for category in bill::Category::ALL {
            held.push(format!("{:?}", bill::list(db, category).unwrap()));
        }
        let profile = split_profile::active(db).unwrap().id;
        held.push(format!("{:?}", split::shares(db, profile).unwrap()));
        for block in Block::ALL {
            held.push(format!("{:?}", setting::get(db, block.key()).unwrap()));
        }
        let plan = db::retirement_plan::get(db).unwrap();
        let cadence = setting::get(db, key::PAY_PERIODS_PER_YEAR).unwrap();
        held.push(format!("{plan:?} {cadence:?}"));
        held
    }

    /// An imported database with a transaction and a bill the fixture workbook
    /// would not put back, a retirement plan, and an archived account, which an import
    /// opens before anything can refuse it.
    fn in_use() -> Db {
        let db = imported(&["Vacation"], &["Home Down Payment"]);
        let checking = account::by_code(&db, "CHK", account::Kind::Cash).unwrap();
        let date = crate::test_support::day(2026, 8, 1);
        charge(&db, checking.unwrap().id, date, 5_000);
        let rent = bill::NewBill {
            label: "Rent".to_string(),
            cents: Cents::from_dollars(1_000),
            category: bill::Category::Housing,
            sort: 0,
        };
        bill::insert(&db, &rent).unwrap();
        db::retirement_plan::set(&db, &crate::test_support::retirement_plan()).unwrap();
        let card = account::insert(&db, "CC1", "Card One", account::Kind::Credit, 0, None).unwrap();
        account::set_archived(&db, card, true).unwrap();
        db
    }

    #[test]
    fn a_second_import_without_replace_is_refused_and_changes_nothing() {
        let db = in_use();
        let before = contents(&db);

        let err = import_into(&db, &["Boat"], &[], false).unwrap_err();

        assert!(err.to_string().contains("--replace"), "{err}");
        assert_eq!(contents(&db), before);
    }

    /// A `Cash` or `Credit` sheet with a row for each amount and code.
    fn ledger_sheet(rows: &[(i64, &str)]) -> SheetRange {
        let mut range = Range::new((0, 0), (rows.len() as u32, 3));
        for (row, (dollars, code)) in (1..).zip(rows) {
            let date = CellData::DateTimeIso("2026-08-12".to_string());
            range.set_value((row, 0), date);
            range.set_value((row, 1), CellData::Int(*dollars));
            range.set_value((row, 2), CellData::String(code.to_string()));
        }
        range
    }

    /// The ledgers are read after the clear, the accounts and the settings, so
    /// all of those have to be undone. A code is unknown to a ledger when only
    /// the other kind has it.
    #[test]
    fn a_replace_refused_over_an_unknown_account_code_names_its_cell_and_changes_nothing() {
        for (name, rows, message) in [
            (
                "Cash",
                [(50, "CHK"), (75, "CC2")],
                r#"Cash!C3: no Cash account with code "CC2""#,
            ),
            (
                "Credit",
                [(50, "CC2"), (75, "CHK")],
                r#"Credit!C3: no Credit account with code "CHK""#,
            ),
        ] {
            let db = in_use();
            let before = contents(&db);
            let mut sheets = workbook(&["Boat"], &[]);
            let constants = sheets.get_mut("Constants").unwrap();
            let text = |s: &str| CellData::String(s.to_string());
            constants.set_value((3, 0), text("NST"));
            constants.set_value((1, 2), text("CC2"));
            constants.set_value((1, 6), CellData::Int(24)); // G2
            sheets.insert(name, ledger_sheet(&rows));

            let today = crate::test_support::day(2026, 8, 12);
            let err = import_from(&db, &mut sheets, today, true).unwrap_err();

            assert!(format!("{err:#}").contains(message), "{err:#}");
            assert_eq!(contents(&db), before, "{name}");
        }
    }

    /// Two databases a `--replace` has gone over once `set` had put the owner's
    /// settings in them: one by a run that reached `Savings`, and one by a run
    /// that stopped after the accounts, which clears `setting` just the same.
    fn replaced_after(set: impl Fn(&Db)) -> [Db; 2] {
        [true, false].map(|configured| {
            let db = imported(&["Vacation"], &["Home Down Payment"]);
            set(&db);
            if !configured {
                for block in Block::ALL {
                    setting::clear(&db, block.key()).unwrap();
                }
            }
            let report = import_into(&db, &["Vacation"], &["Home Down Payment"], true).unwrap();
            assert_eq!(matches!(report, Report::Full(_)), configured, "{report:?}");
            db
        })
    }

    #[test]
    fn a_replace_keeps_the_retirement_plan() {
        let plan = crate::test_support::retirement_plan();
        for db in replaced_after(|db| db::retirement_plan::set(db, &plan).unwrap()) {
            assert_eq!(db::retirement_plan::get(&db).unwrap(), Some(plan.clone()));
        }
    }

    #[test]
    fn a_replace_keeps_the_investment_account() {
        let holdings = |db: &Db| {
            let found = account::by_code(db, "BRK", account::Kind::Investment).unwrap();
            found.unwrap().id
        };
        for db in replaced_after(|db| {
            let kind = account::Kind::Investment;
            let taxed = Some(account::TaxTreatment::Taxable);
            account::insert(db, "BRK", "Holdings", kind, 0, taxed).unwrap();
            setting::set(db, key::INVESTMENT_ACCOUNT, holdings(db)).unwrap();
        }) {
            assert_eq!(
                setting::get(&db, key::INVESTMENT_ACCOUNT).unwrap(),
                Some(holdings(&db))
            );
        }
    }

    /// Each default is a different account, so one written under the other's
    /// key shows.
    #[test]
    fn a_replace_keeps_the_accounts_the_money_forms_open_on() {
        let account = |db: &Db, source| {
            let code = match source {
                Source::Transfer => "SAV",
                Source::Payment => "CHK",
            };
            let found = account::by_code(db, code, account::Kind::Cash).unwrap();
            found.unwrap().id
        };
        for db in replaced_after(|db| {
            for source in Source::ALL {
                setting::set(db, source.key(), account(db, source)).unwrap();
            }
        }) {
            for source in Source::ALL {
                assert_eq!(
                    setting::get(&db, source.key()).unwrap(),
                    Some(account(&db, source)),
                    "{}",
                    source.key()
                );
            }
        }
    }

    #[test]
    fn a_replace_keeps_the_gates_priority_names_and_switches() {
        let order = gate::Priority::default().moved(gate::Gate::Roth, 0);
        for db in replaced_after(|db| {
            setting::set(db, gate::PRIORITY, order).unwrap();
            gate::rename(db, gate::Gate::Roth, "Nest Egg").unwrap();
            gate::Gate::Roth.set_off(db, true).unwrap();
        }) {
            assert_eq!(setting::get(&db, gate::PRIORITY).unwrap(), Some(order));
            let names = gate::Names::load(&db).unwrap();
            assert_eq!(names.of(gate::Gate::Roth), "Nest Egg");
            assert!(gate::Gate::Roth.is_off(&db).unwrap());
            assert!(!gate::Gate::EmergencyFund.is_off(&db).unwrap());
            assert_eq!(
                names.of(gate::Gate::EmergencyFund),
                gate::Gate::EmergencyFund.label()
            );
        }
    }
}
