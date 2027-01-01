use super::cell::{self, as_cents, as_text};
use super::{SheetRange, Workbook, sheet};
use crate::db::account::{self, Account};
use crate::db::goal::{self, NewGoal};
use crate::db::recurring_goal::{self, Cadence};
use crate::db::setting::Key;
use crate::db::{Db, GoalId, SplitId, setting, split};
use crate::gate::Gate;
use crate::money::Cents;
use crate::plan_line::Line;
use crate::savings_block::Block;
use anyhow::{Context, Result, bail};
use calamine::Data;
use chrono::{Datelike, NaiveDate};

#[derive(Debug, Default)]
pub struct Imported {
    pub goals: usize,
    pub buckets: usize,
    pub recurring_goals: usize,
    /// Rows that were not imported though they hold more than a heading does,
    /// described the way [`super::ledger::Imported::skipped`] describes its own.
    pub skipped: Vec<String>,
}

/// Which account each block of the sheet belongs to.
///
/// Resolved once, before anything is written, so that a `--replace` -- which
/// clears `setting` -- cannot take the mapping out from under the read that
/// needs it. See [`containers`].
#[derive(Debug)]
pub struct Containers {
    pub goals: Account,
    pub buckets: Account,
}

impl Containers {
    fn of(&self, block: Block) -> &Account {
        match block {
            Block::Goals => &self.goals,
            Block::Buckets => &self.buckets,
        }
    }
}

/// The two container accounts, or `None` while the mapping is unconfigured.
///
/// The three states are deliberately distinct, and the middle one is why this
/// returns an `Option` rather than erroring:
///
/// - **Unset** is not a failure. The sheet names its blocks by position and
///   carries no account code, so a database that has only ever seen
///   `Constants` cannot know the mapping. `import_all` reads that as "stop
///   after the accounts and ask", which is what makes the first import
///   against an empty database a two-step.
/// - **Set and resolving** is the ordinary state.
/// - **Set and dangling** is a corrupt database and a loud error naming the
///   key, per the root `AGENTS.md`: a key pointing at a row that is gone must
///   never be quietly reinterpreted as "not configured", which here would
///   silently re-open the two-step and then import a whole sheet into a
///   container the owner never chose.
///
/// Half-configured -- one key set and the other not -- reads as unset, since
/// there is no half of a `Savings` import to run.
pub fn containers(db: &Db) -> Result<Option<Containers>> {
    let mut found = Vec::with_capacity(Block::ALL.len());
    for block in Block::ALL {
        let key = block.key();
        let Some(id) = setting::get(db, key)? else {
            return Ok(None);
        };
        found.push(
            account::get(db, id)
                .with_context(|| format!("setting {key} names the {} block", block.label()))?,
        );
    }
    let mut found = found.into_iter();
    Ok(Some(Containers {
        goals: found.next().expect("Block::ALL names the goal block"),
        buckets: found.next().expect("Block::ALL names the bucket block"),
    }))
}

/// Write the mapping back, after a `--replace` has cleared `setting`.
///
/// The accounts it names outlive the clear -- `account` is not an imported
/// table -- so the mapping is still true, and losing it would turn every
/// `--replace` back into a two-step import.
pub fn set_containers(db: &Db, containers: &Containers) -> Result<()> {
    for block in Block::ALL {
        setting::set(db, block.key(), containers.of(block).id)?;
    }
    Ok(())
}

/// `Planning!J7` forces this bucket's interest weight to zero.
///
/// Matched loosely with `contains`, not equality: a rename in the workbook
/// (this bucket has been renamed before) must not silently make it
/// interest-eligible and misallocate every future interest posting.
///
/// Deliberately holds the same text as [`FUTURE_HOUSING_SUBSTRING`]
/// rather than deriving from it. The two answer different questions -- one is
/// `Planning!J7`'s interest weight, the other is which bucket the Future
/// Housing split lands in -- and collapsing them would couple the day one of
/// them needs to change.
const INTEREST_INELIGIBLE_SUBSTRING: &str = "Down Payment";

/// What the bucket the Future Housing split lands in is called.
pub(super) const FUTURE_HOUSING_SUBSTRING: &str = "Down Payment";

/// Where a matched goal's id is recorded.
#[derive(Copy, Clone, Debug)]
enum Recorded {
    Setting(Key<GoalId>),
    /// As the destination of this split.
    Split(SplitId),
}

impl std::fmt::Display for Recorded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Recorded::Setting(key) => write!(f, "{key}"),
            Recorded::Split(_) => f.write_str("the Future Housing split's goal"),
        }
    }
}

/// One goal, matched by name here and recorded for the readers
/// to resolve back by id.
///
/// Name matching happens at import, once, and never at read time: several
/// names repeat in the live goal block -- one appears three times -- so
/// nothing downstream may key a goal by name.
#[derive(Debug)]
struct GoalMatch {
    record_in: Recorded,
    substring: &'static str,
    found: Option<(GoalId, String)>,
}

impl GoalMatch {
    fn new(key: Key<GoalId>, substring: &'static str) -> Self {
        GoalMatch {
            record_in: Recorded::Setting(key),
            substring,
            found: None,
        }
    }

    fn future_housing(split: SplitId) -> Self {
        GoalMatch {
            record_in: Recorded::Split(split),
            substring: FUTURE_HOUSING_SUBSTRING,
            found: None,
        }
    }

    fn gate(gate: Gate) -> Self {
        GoalMatch::new(gate.key(), gate.substring())
    }

    /// Offer a freshly inserted goal to this key.
    ///
    /// A second match is refused rather than resolved by a rule like "first
    /// wins": choosing wrongly would send a whole Planning line's money to
    /// the wrong goal, silently, which is the failure this indirection
    /// removes.
    fn offer(&mut self, id: GoalId, name: &str) -> Result<()> {
        if !name.contains(self.substring) {
            return Ok(());
        }
        if let Some((first_id, first_name)) = &self.found {
            bail!(
                "{} is ambiguous: goals {first_id} {first_name:?} and {id} {name:?} both match {:?}",
                self.record_in,
                self.substring
            );
        }
        self.found = Some((id, name.to_string()));
        Ok(())
    }

    /// No match writes nothing, which downstream means the destination is
    /// not configured.
    fn record(&self, db: &Db) -> Result<()> {
        let Some((id, _)) = &self.found else {
            return Ok(());
        };
        match self.record_in {
            Recorded::Setting(key) => setting::set(db, key, *id),
            Recorded::Split(split) => {
                split::set_destination(db, split, split::Destination::Goal(*id))
            }
        }
    }
}

/// Whether a named row of the goal block could be a heading rather than a goal,
/// going by its `Current` and `Goal` cells.
///
/// The block has headings among its goals, and a repeated header row carries
/// text in all three columns, so text alone never makes a goal of a row. A
/// readable figure does, and so does an error, which no heading holds.
fn is_heading(current: &Data, target: &Data) -> bool {
    [current, target]
        .iter()
        .all(|c| as_cents(c).is_none() && !matches!(c, Data::Error(_)))
}

/// Why a row whose name cell is not text is skipped.
fn unreadable_name(label: &Data) -> String {
    if cell::is_blank(label) {
        "missing name".to_string()
    } else {
        format!("name is not text: {}", cell::shown(label))
    }
}

/// A raw bucket row, scanned but not yet inserted.
#[derive(Debug)]
struct BucketRow {
    name: String,
    current: Cents,
    target: Cents,
}

/// Scans `Savings!I:K` from row 6, stopping at the first row blank in all
/// three columns.
///
/// Unlike the goal block, the bucket block is contiguous, so scanning the
/// whole sheet the way the goal loop does would import any stray text further
/// down column I as a phantom bucket carrying a real allocation, silently
/// corrupting the container reconciliation. Stopping at the first blank still
/// allows the block to grow another bucket.
///
/// That same contiguity is what makes a named row with a blank `J` or `K` a
/// hard error: the scan has already ended at the first blank name, so such a
/// row is a bucket with a missing figure rather than a heading or a footer.
/// Skipping it would drop the bucket's balance from the container's
/// allocations and leave the unallocated remainder wrong by that much -- the
/// way half a bill is an error rather than a skip.
///
/// A name that is filled but is not text, or that is blank beside a figure, is
/// a bucket whose name cannot be read, and ending on it would drop every bucket
/// below. No total can be mistaken for one: the block's own is above it, in
/// `J1`.
fn bucket_rows(range: &SheetRange) -> Result<Vec<BucketRow>> {
    let at = |row: usize, col: usize| cell::at(range, row, col);
    let mut rows = Vec::new();
    for row in 5..range.height() {
        let Some(name) = cell::text_or_blank(&at(row, 8), &cell::name("Savings", row, 8))? else {
            if let Some(col) = [9, 10].into_iter().find(|&c| !cell::is_blank(&at(row, c))) {
                bail!(
                    "Savings row {} is half a bucket: {} has no name, beside {} holding {}",
                    row + 1,
                    cell::name("Savings", row, 8),
                    cell::name("Savings", row, col),
                    cell::shown(&at(row, col))
                );
            }
            break;
        };
        let cents =
            |col| cell::number_or_blank(&at(row, col), &cell::name("Savings", row, col), as_cents);
        let current = cents(9)?.with_context(|| {
            format!(
                "Savings row {} is half a bucket: {name:?} has no current value",
                row + 1
            )
        })?;
        let target = cents(10)?.with_context(|| {
            format!(
                "Savings row {} is half a bucket: {name:?} has no goal",
                row + 1
            )
        })?;
        rows.push(BucketRow {
            name,
            current,
            target,
        });
    }
    Ok(rows)
}

/// The two blocks, into the two containers [`containers`] resolved.
///
/// The containers are passed in rather than read here, so that the one read
/// happens before a `--replace` clears `setting` -- and so that this cannot
/// be called at all against a database that has not been configured.
///
/// Nothing here writes `account.interest_policy`. How a container divides an
/// interest posting is a judgment about that account rather than a fact the
/// sheet carries, so it is typed on the Accounts screen and left alone by
/// every import after the row's first insert.
///
/// `future_housing` is the split to point at the Down Payment bucket, or
/// `None` where its destination is not the sheet's to set.
pub fn import(
    db: &Db,
    sheets: &mut impl Workbook,
    today: NaiveDate,
    containers: &Containers,
    future_housing: Option<SplitId>,
) -> Result<Imported> {
    let range = sheet(sheets, "Savings")?;
    import_range(db, &range, today, containers, future_housing)
}

fn import_range(
    db: &Db,
    range: &SheetRange,
    today: NaiveDate,
    containers: &Containers,
    future_housing: Option<SplitId>,
) -> Result<Imported> {
    let at = |row: usize, col: usize| cell::at(range, row, col);

    let batch = goal::insert_batch(db, goal::BatchKind::Import, today)?;
    let mut report = Imported::default();

    // Each key is offered goals from one block only -- Roth, Bill Payments
    // and Housing from the goal block; Emergency Fund, Down Payment and
    // Mom & Dad from the bucket block -- so a future goal named "Emergency
    // Dental" in the wrong block cannot hijack a line's destination.
    let mut roth = GoalMatch::gate(Gate::Roth);
    let mut emergency = GoalMatch::gate(Gate::EmergencyFund);
    let mut future_housing = future_housing.map(GoalMatch::future_housing);
    let matched = |line: Line| -> GoalMatch {
        let (key, substring) = line
            .owned_goal()
            .expect("this line is matched by name at import");
        GoalMatch::new(key, substring)
    };
    let mut bills = matched(Line::Bills);
    let mut current_housing = matched(Line::CurrentHousing);
    let mut mom_and_dad = matched(Line::MomAndDad);

    // --- The goal block: A=name, B=current, C=goal, E=goal date, row 6 on ---
    for row in 5..range.height() {
        let (label, current, target) = (at(row, 0), at(row, 1), at(row, 2));
        // A name alone is a heading, and nothing at all is the block's gap.
        if cell::is_blank(&current) && cell::is_blank(&target) {
            continue;
        }
        // Past here a row is a goal or is listed: a total and a repeated header
        // row look the same as a goal somebody mistyped.
        let mut skip = |col, reason: String| {
            let name = cell::name("Savings", row, col);
            report.skipped.push(format!("{name}: {reason}"));
        };
        let Some(name) = as_text(&label) else {
            skip(0, unreadable_name(&label));
            continue;
        };
        if is_heading(&current, &target) {
            let (col, what, value) = if cell::is_blank(&current) {
                (2, "goal", &target)
            } else {
                (1, "current value", &current)
            };
            skip(
                col,
                format!("{what} is not a number: {}", cell::shown(value)),
            );
            continue;
        }
        let cents =
            |col, value| cell::number_or_blank(value, &cell::name("Savings", row, col), as_cents);
        let (current, target) = match (cents(1, &current)?, cents(2, &target)?) {
            (Some(current), Some(target)) => (current, target),
            (None, _) => {
                skip(1, "missing current value".to_string());
                continue;
            }
            (_, None) => {
                skip(2, "missing goal".to_string());
                continue;
            }
        };
        // Only once the row is known to be a goal: a header row carries the
        // column's title here.
        let goal_date = cell::date_or_blank(&at(row, 4), &cell::name("Savings", row, 4))?;
        let id = goal::insert(
            db,
            &NewGoal {
                name: name.clone(),
                container_account_id: containers.goals.id,
                base_cents: target,
                goal_date,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: report.goals as i64,
                // The sheet's goal column holds whatever the owner typed, tax
                // included where they applied it, and carries no flag beside
                // it. An imported goal therefore arrives holding its target,
                // which is what untaxed means -- and holding one at all,
                // which is what not floating means.
                taxed: false,
                floating: false,
                note: None,
            },
        )?;
        roth.offer(id, &name)?;
        bills.offer(id, &name)?;
        current_housing.offer(id, &name)?;
        goal::insert_allocation(
            db,
            id,
            today,
            current,
            Some(goal::BatchKind::Import.note()),
            Some(batch),
        )?;
        report.goals += 1;
    }

    // --- The bucket block: I=name, J=current, K=goal, row 6 on ---
    for b in bucket_rows(range)? {
        let eligible = !b.name.contains(INTEREST_INELIGIBLE_SUBSTRING);
        let id = goal::insert(
            db,
            &NewGoal {
                name: b.name.clone(),
                container_account_id: containers.buckets.id,
                base_cents: b.target,
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: eligible,
                sort: report.buckets as i64,
                taxed: false,
                floating: false,
                note: None,
            },
        )?;
        emergency.offer(id, &b.name)?;
        if let Some(goal) = &mut future_housing {
            goal.offer(id, &b.name)?;
        }
        mom_and_dad.offer(id, &b.name)?;
        goal::insert_allocation(
            db,
            id,
            today,
            b.current,
            Some(goal::BatchKind::Import.note()),
            Some(batch),
        )?;
        report.buckets += 1;
    }

    roth.record(db)?;
    emergency.record(db)?;
    if let Some(goal) = future_housing {
        goal.record(db)?;
    }
    bills.record(db)?;
    current_housing.record(db)?;
    mom_and_dad.record(db)?;

    // --- Recurring Goals: O=name, P=date, Q=amount, cadence from the header
    // rows ---
    let mut cadence: Option<Cadence> = None;
    for row in 0..range.height() {
        let label = as_text(&at(row, 14));
        if let Some(label) = &label {
            if label.starts_with("Annual Goals") {
                cadence = Some(Cadence::Annual);
                continue;
            }
            if label.starts_with("Biannual Goals") {
                // The workbook's "biannual" means every two years.
                cadence = Some(Cadence::Biennial);
                continue;
            }
        }
        let Some(cadence) = cadence else {
            continue;
        };
        let (due, amount) = (at(row, 15), at(row, 16));
        // A name alone is a heading, and nothing at all is a gap.
        if cell::is_blank_date(&due) && cell::is_blank(&amount) {
            continue;
        }
        let (due_cell, amount_cell) = (
            cell::name("Savings", row, 15),
            cell::name("Savings", row, 16),
        );
        let mut skip = |cell: &str, reason: &str| report.skipped.push(format!("{cell}: {reason}"));
        let Some(name) = label else {
            skip(
                &cell::name("Savings", row, 14),
                &unreadable_name(&at(row, 14)),
            );
            continue;
        };
        // Text with nothing readable beside it may be a title rather than an
        // entry, so it never stops the import.
        match (as_text(&due), as_text(&amount)) {
            (Some(_), other) if other.is_some() || cell::is_blank(&amount) => {
                skip(
                    &due_cell,
                    &format!("unreadable date: {}", cell::shown(&due)),
                );
                continue;
            }
            (None, Some(_)) if cell::is_blank_date(&due) => {
                skip(&due_cell, "missing date");
                continue;
            }
            _ => {}
        }
        let (date, amount) = match (
            cell::date_or_blank(&due, &due_cell)?,
            cell::number_or_blank(&amount, &amount_cell, as_cents)?,
        ) {
            (Some(date), Some(amount)) => (date, amount),
            (None, _) => {
                skip(&due_cell, "missing date");
                continue;
            }
            (_, None) => {
                skip(&amount_cell, "missing amount");
                continue;
            }
        };
        recurring_goal::insert(
            db,
            &recurring_goal::NewEntry {
                name,
                month: date.month() as i64,
                base_cents: amount,
                taxed: false,
                cadence,
            },
        )?;
        report.recurring_goals += 1;
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::{Cell, CellErrorType, ExcelDateTime, ExcelDateTimeType, Range};

    fn cell(row: u32, col: u32, value: Data) -> Cell<Data> {
        Cell::new((row, col), value)
    }

    /// The bucket block is contiguous, unlike the goal block (which has a
    /// gap in it). `bucket_rows` must stop at the first blank name in column
    /// I, even when stray text sits further down that column -- otherwise
    /// that text would import as a phantom bucket carrying a real
    /// allocation, corrupting the container reconciliation. The live
    /// workbook does not exhibit that, so it is covered here against a
    /// hand-built range rather than only against the real file.
    #[test]
    fn stops_scanning_at_the_first_blank_name_in_column_i() {
        // A cell at (0, 0) anchors the range's start at A1, matching how
        // calamine reads a real worksheet whose used range begins there.
        let range: SheetRange = Range::from_sparse(vec![
            cell(0, 0, Data::Empty),
            cell(5, 8, Data::String("Alpha".into())),
            cell(5, 9, Data::Float(100.0)),
            cell(5, 10, Data::Float(200.0)),
            cell(6, 8, Data::String("Beta".into())),
            cell(6, 9, Data::Float(50.0)),
            cell(6, 10, Data::Float(75.0)),
            // Row 7: no name -- the block ends here.
            // Stray text further down column I must never be reached.
            cell(10, 8, Data::String("stray note".into())),
            cell(10, 9, Data::Float(999.0)),
            cell(10, 10, Data::Float(999.0)),
        ])
        .unwrap();

        let rows = bucket_rows(&range).unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Beta"]);
        assert_eq!(rows[0].current, Cents::from_dollars(100));
        assert_eq!(rows[0].target, Cents::from_dollars(200));
        assert_eq!(rows[1].current, Cents::from_dollars(50));
        assert_eq!(rows[1].target, Cents::from_dollars(75));
    }

    /// Inside the contiguous block, a row with a name but a blank `J` or `K`
    /// is unambiguously a bucket with a missing figure -- the loop has
    /// already stopped at the first blank name, so it cannot be a heading or
    /// a footer. Dropping it would leave its balance out of the container's
    /// allocations and make the unallocated remainder wrong by that much, so
    /// half a row is an error rather than a skip -- the way half a bill is.
    #[test]
    fn a_bucket_row_missing_an_amount_is_an_error() {
        let range: SheetRange = Range::from_sparse(vec![
            cell(0, 0, Data::Empty),
            cell(5, 8, Data::String("Alpha".into())),
            cell(5, 9, Data::Float(100.0)),
            cell(5, 10, Data::Float(200.0)),
            cell(6, 8, Data::String("Beta".into())),
            // Row 7 has a name and a target, but no current value.
            cell(6, 10, Data::Float(75.0)),
        ])
        .unwrap();

        let err = bucket_rows(&range).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("Savings row 7"), "{text}");
        assert!(text.contains("Beta"), "{text}");
    }

    /// Two goals matching one gate's substring has no safe resolution. A rule
    /// like "first wins" would silently gate the entire waterfall on whichever
    /// goal happened to sort earlier in the sheet.
    #[test]
    fn a_second_match_makes_the_gate_ambiguous() {
        let mut gate = GoalMatch::gate(Gate::Roth);
        gate.offer(GoalId(1), "Roth IRA").unwrap();

        let err = gate.offer(GoalId(2), "Roth 401k Rollover").unwrap_err();
        let text = err.to_string();
        assert!(text.contains("planning.goal.roth_id"), "{text}");
        assert!(text.contains("Roth IRA"), "{text}");
        assert!(text.contains("Roth 401k Rollover"), "{text}");
    }

    /// No match leaves the gate unrecorded, which downstream means "off".
    #[test]
    fn a_gate_with_no_matching_goal_stays_unrecorded() {
        let mut gate = GoalMatch::gate(Gate::Roth);
        gate.offer(GoalId(1), "Vacation 2027").unwrap();
        gate.offer(GoalId(2), "Christmas Gifts").unwrap();
        assert!(gate.found.is_none());
    }

    /// Matching is by substring, not equality: the live sheet names these
    /// "Roth IRA", "Emergency Savings", and "Home Down Payment".
    #[test]
    fn a_gate_matches_on_a_substring_of_the_goal_name() {
        let mut gate = GoalMatch::gate(Gate::EmergencyFund);
        gate.offer(GoalId(7), "Emergency Savings").unwrap();
        assert_eq!(
            gate.found,
            Some((GoalId(7), "Emergency Savings".to_string()))
        );
    }

    /// Each line matched at import is offered goals from one block only. An
    /// goal-block goal must not be able to claim a bucket-block line's key: the two
    /// blocks are different containers, and a line pointed at the wrong one
    /// transfers real money to the wrong bank.
    #[test]
    fn a_line_matches_a_goal_by_a_substring_of_its_name() {
        let (key, substring) = Line::Bills.owned_goal().unwrap();
        let mut m = GoalMatch::new(key, substring);
        m.offer(GoalId(3), "Vacation 2027").unwrap();
        m.offer(GoalId(4), "Bill Payments").unwrap();
        assert_eq!(m.found, Some((GoalId(4), "Bill Payments".to_string())));
    }

    /// The sheet names its blocks by position, so a database that has only
    /// ever seen `Constants` cannot know the mapping. That is not a failure:
    /// it is what makes the first import a two-step.
    #[test]
    fn unconfigured_containers_read_as_unset_rather_than_as_an_error() {
        let db = crate::db::open_in_memory().unwrap();
        assert!(containers(&db).unwrap().is_none());
    }

    /// Half configured is still unconfigured: there is no half of a `Savings`
    /// import to run.
    #[test]
    fn one_container_alone_reads_as_unset() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 0, None).unwrap();
        setting::set(&db, Block::Goals.key(), id).unwrap();
        assert!(containers(&db).unwrap().is_none());
    }

    /// A key naming a row that is gone is a corrupt database, and must never
    /// be reinterpreted as "not configured" -- which would silently re-open
    /// the two-step and then import a whole sheet into a container the owner
    /// never chose. The error names the key and the block.
    #[test]
    fn a_container_setting_pointing_at_a_missing_account_is_an_error() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 0, None).unwrap();
        setting::set(&db, Block::Goals.key(), id).unwrap();
        setting::set(&db, Block::Buckets.key(), crate::db::AccountId(999)).unwrap();

        let err = containers(&db).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains(Block::Buckets.key().name()), "{text}");
        assert!(text.contains("999"), "{text}");
    }

    /// Both keys set and resolving is the ordinary state, and each block gets
    /// the account its own key names -- a transposition here would send a
    /// whole sheet's rows to the wrong container.
    #[test]
    fn configured_containers_resolve_to_the_accounts_their_keys_name() {
        let db = crate::db::open_in_memory().unwrap();
        let goals = account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 0, None).unwrap();
        let buckets =
            account::insert(&db, "BKR", "Brokerage", account::Kind::Cash, 1, None).unwrap();
        setting::set(&db, Block::Goals.key(), goals).unwrap();
        setting::set(&db, Block::Buckets.key(), buckets).unwrap();

        let found = containers(&db).unwrap().unwrap();
        assert_eq!(found.goals.id, goals);
        assert_eq!(found.buckets.id, buckets);
    }

    /// The mapping is written back after a `--replace` has cleared `setting`,
    /// so only the first import against an empty database is ever two steps.
    #[test]
    fn set_containers_puts_the_mapping_back() {
        let db = crate::db::open_in_memory().unwrap();
        let goals = account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 0, None).unwrap();
        let buckets =
            account::insert(&db, "BKR", "Brokerage", account::Kind::Cash, 1, None).unwrap();
        setting::set(&db, Block::Goals.key(), goals).unwrap();
        setting::set(&db, Block::Buckets.key(), buckets).unwrap();
        let held = containers(&db).unwrap().unwrap();

        for block in Block::ALL {
            setting::clear(&db, block.key()).unwrap();
        }
        assert!(containers(&db).unwrap().is_none());

        set_containers(&db, &held).unwrap();

        let found = containers(&db).unwrap().unwrap();
        assert_eq!(found.goals.id, goals);
        assert_eq!(found.buckets.id, buckets);
    }

    /// Two goals matching one line's substring has no safe resolution, the
    /// same as for a gate.
    #[test]
    fn a_second_match_makes_a_lines_goal_ambiguous() {
        let (key, substring) = Line::MomAndDad.owned_goal().unwrap();
        let mut m = GoalMatch::new(key, substring);
        m.offer(GoalId(1), "Mom & Dad").unwrap();

        let err = m.offer(GoalId(2), "Mom & Dad Travel").unwrap_err();
        let text = err.to_string();
        assert!(text.contains("planning.goal.mom_and_dad_id"), "{text}");
        assert!(text.contains("Mom & Dad Travel"), "{text}");
    }

    /// `Savings` with `cells` in it, imported into `db`, which gains the two
    /// container accounts it returns beside the import's report.
    fn import_into(db: &Db, cells: Vec<(u32, u32, Data)>) -> Result<(Containers, Imported)> {
        let container = |code, name, sort| {
            let id = account::insert(db, code, name, account::Kind::Cash, sort, None).unwrap();
            account::get(db, id).unwrap()
        };
        let containers = Containers {
            goals: container("SAV", "Rainy Day", 0),
            buckets: container("BKR", "Brokerage", 1),
        };
        let mut sheet = Range::new((0, 0), (12, 16));
        for (row, col, value) in cells {
            sheet.set_value((row, col), value);
        }
        let today = NaiveDate::from_ymd_opt(2026, 8, 12).unwrap();

        let report = import_range(db, &sheet, today, &containers, None)?;
        Ok((containers, report))
    }

    /// What each goal and bucket is called and holds, in the sheet's order,
    /// once `cells` are imported into a fresh database.
    fn import_cells(cells: Vec<(u32, u32, Data)>) -> Result<Vec<(String, Cents)>> {
        let db = crate::db::open_in_memory().unwrap();
        let (containers, _) = import_into(&db, cells)?;

        let mut held = Vec::new();
        for container in [containers.goals.id, containers.buckets.id] {
            let mut rows = goal::list_with_balances(&db, container).unwrap();
            rows.sort_by_key(|g| g.goal.sort);
            held.extend(rows.into_iter().map(|g| (g.goal.name, g.current)));
        }
        Ok(held)
    }

    fn text(s: &str) -> Data {
        Data::String(s.into())
    }

    /// What a cell nobody filled in can hold: nothing, what a formula
    /// returning `""` leaves, or a stray space.
    fn blanks() -> [Data; 3] {
        [Data::Empty, text(""), text("  ")]
    }

    /// The three cells of one row, from column `first` on.
    fn row(row: u32, first: u32, values: [Data; 3]) -> Vec<(u32, u32, Data)> {
        (first..)
            .zip(values)
            .map(|(col, v)| (row, col, v))
            .collect()
    }

    fn refusal(cells: Vec<(u32, u32, Data)>) -> String {
        match import_cells(cells) {
            Err(err) => format!("{err:#}"),
            Ok(held) => panic!("imported without a word, holding {held:?}"),
        }
    }

    #[test]
    fn a_goal_with_one_figure_beside_an_unreadable_one_is_refused_naming_the_cell() {
        let ref_error = Data::Error(CellErrorType::Ref);
        for (current, target, expected) in [
            (
                text("$100"),
                Data::Float(200.0),
                "Savings!B7 is not a number: \"$100\"",
            ),
            (
                Data::Float(100.0),
                text("TBD"),
                "Savings!C7 is not a number: \"TBD\"",
            ),
            (
                ref_error.clone(),
                Data::Float(200.0),
                "Savings!B7 is not a number: #REF!",
            ),
            (
                Data::Float(100.0),
                ref_error,
                "Savings!C7 is not a number: #REF!",
            ),
        ] {
            assert_eq!(
                refusal(row(6, 0, [text("Alpha"), current, target])),
                expected
            );
        }
    }

    /// No heading holds an error, so one is a broken goal whatever is beside
    /// it.
    #[test]
    fn a_goal_with_an_error_and_no_readable_figure_is_refused_naming_the_cell() {
        let error = || Data::Error(CellErrorType::Ref);
        for (current, target, cell) in [
            (error(), Data::Empty, "B7"),
            (Data::Empty, error(), "C7"),
            (error(), error(), "B7"),
        ] {
            assert_eq!(
                refusal(row(6, 0, [text("Alpha"), current, target])),
                format!("Savings!{cell} is not a number: #REF!")
            );
        }
    }

    #[test]
    fn a_heading_in_the_goal_block_is_skipped_and_the_goals_around_it_still_import() {
        let mut headings = vec![[text("Name"), text("Current"), text("Goal")]];
        headings.extend(blanks().map(|b| [text("Someday"), b.clone(), b]));
        for heading in headings {
            let mut cells = row(5, 0, [text("Alpha"), Data::Float(100.0), Data::Int(200)]);
            cells.extend(row(6, 0, heading));
            cells.push((6, 4, text("Goal Date")));
            cells.extend(row(8, 0, [text("Beta"), Data::Int(0), Data::Float(75.0)]));

            assert_eq!(
                import_cells(cells).unwrap(),
                [
                    ("Alpha".to_string(), Cents::from_dollars(100)),
                    ("Beta".to_string(), Cents::ZERO),
                ]
            );
        }
    }

    /// A total under the block is a name beside one figure, so the row is read
    /// as unfinished rather than as a broken goal.
    #[test]
    fn a_named_row_with_one_figure_and_a_blank_is_skipped_in_the_goal_block() {
        for blank in blanks() {
            for (current, target) in [
                (Data::Float(100.0), blank.clone()),
                (blank, Data::Float(200.0)),
            ] {
                let cells = row(6, 0, [text("Alpha"), current, target]);
                assert_eq!(import_cells(cells).unwrap(), []);
            }
        }
    }

    /// Read as blank, the name would end the scan and take every bucket below
    /// it out of the import.
    #[test]
    fn a_bucket_name_that_is_filled_but_not_text_is_refused_naming_the_cell() {
        for (name, shown) in [
            (Data::Error(CellErrorType::Ref), "#REF!"),
            (Data::Float(2027.0), "2027"),
        ] {
            let mut cells = row(5, 8, [text("Alpha"), Data::Int(100), Data::Int(200)]);
            cells.extend(row(6, 8, [name, Data::Int(50), Data::Int(75)]));
            cells.extend(row(7, 8, [text("Beta"), Data::Int(25), Data::Int(75)]));

            assert_eq!(refusal(cells), format!("Savings!I7 is not text: {shown}"));
        }
    }

    #[test]
    fn a_bucket_figure_that_is_filled_but_not_a_number_is_refused_showing_what_it_holds() {
        for (current, target, expected) in [
            (
                text("$100"),
                Data::Int(200),
                "Savings!J6 is not a number: \"$100\"",
            ),
            (
                Data::Int(100),
                Data::Error(CellErrorType::Ref),
                "Savings!K6 is not a number: #REF!",
            ),
        ] {
            assert_eq!(
                refusal(row(5, 8, [text("Alpha"), current, target])),
                expected
            );
        }
    }

    /// What lies past the end of the block is not part of it, so nothing there
    /// is refused either.
    #[test]
    fn a_blank_bucket_name_ends_the_scan_before_anything_further_down_column_i() {
        for blank in blanks() {
            for stray in [
                text("stray note"),
                Data::Int(999),
                Data::Error(CellErrorType::Ref),
            ] {
                let mut cells = row(5, 8, [text("Alpha"), Data::Int(100), Data::Int(200)]);
                cells.push((6, 8, blank.clone()));
                cells.push((8, 8, stray));

                assert_eq!(
                    import_cells(cells).unwrap(),
                    [("Alpha".to_string(), Cents::from_dollars(100))]
                );
            }
        }
    }

    fn goal_with_date(date: Data) -> Vec<(u32, u32, Data)> {
        let mut cells = row(5, 0, [text("Alpha"), Data::Int(100), Data::Int(200)]);
        cells.push((5, 4, date));
        cells
    }

    /// The last is a real date in a cell that has lost its date format, which
    /// reaches the import as a bare serial number.
    #[test]
    fn a_goal_date_that_is_filled_but_not_a_date_is_refused_naming_the_cell() {
        for (date, shown) in [
            (text("8/12/2027"), "\"8/12/2027\""),
            (Data::Error(CellErrorType::Ref), "#REF!"),
            (Data::Float(46611.0), "46611"),
        ] {
            assert_eq!(
                refusal(goal_with_date(date)),
                format!("Savings!E6 is not a date: {shown}")
            );
        }
    }

    #[test]
    fn a_goal_with_a_blank_date_is_imported_undated_and_a_real_date_is_kept() {
        let imported_date = |date| {
            let db = crate::db::open_in_memory().unwrap();
            import_into(&db, goal_with_date(date)).unwrap();
            let goals = goal::all_with_balances(&db).unwrap();
            assert_eq!(goals.len(), 1);
            goals[0].goal.goal_date
        };

        for blank in blanks() {
            assert_eq!(imported_date(blank), None);
        }
        let date = ExcelDateTime::new(46611.0, ExcelDateTimeType::DateTime, false);
        assert_eq!(
            imported_date(Data::DateTime(date)),
            NaiveDate::from_ymd_opt(2027, 8, 12)
        );
    }

    #[test]
    fn a_goal_dated_zero_is_imported_undated() {
        let db = crate::db::open_in_memory().unwrap();
        let zero = ExcelDateTime::new(0.0, ExcelDateTimeType::DateTime, false);
        import_into(&db, goal_with_date(Data::DateTime(zero))).unwrap();

        let goals = goal::all_with_balances(&db).unwrap();
        assert_eq!(goals.len(), 1);
        assert_eq!(goals[0].goal.goal_date, None);
    }

    /// What the import lists as skipped, `cells` standing between two goals
    /// that have to come in around them.
    fn skipped_among_goals(cells: Vec<(u32, u32, Data)>) -> Vec<String> {
        let mut sheet = row(5, 0, [text("Alpha"), Data::Int(100), Data::Int(200)]);
        sheet.extend(cells);
        sheet.extend(row(8, 0, [text("Beta"), Data::Int(50), Data::Int(75)]));

        let db = crate::db::open_in_memory().unwrap();
        let (_, report) = import_into(&db, sheet).unwrap();
        let mut names: Vec<_> = goal::all_with_balances(&db)
            .unwrap()
            .into_iter()
            .map(|g| g.goal.name)
            .collect();
        names.sort();
        assert_eq!(names, ["Alpha", "Beta"]);
        assert_eq!(report.goals, 2);
        report.skipped
    }

    /// An unreadable figure is beside an unreadable name in the last, where
    /// nothing says the row is a goal, so it is listed rather than refused.
    #[test]
    fn a_goal_row_whose_name_is_not_text_is_listed_as_skipped_showing_what_it_holds() {
        let error = || Data::Error(CellErrorType::Ref);
        for (name, current, target, shown) in [
            (Data::Float(2027.0), Data::Int(10), Data::Int(20), "2027"),
            (error(), Data::Int(10), Data::Int(20), "#REF!"),
            (Data::Int(7), Data::Int(10), Data::Empty, "7"),
            (error(), error(), Data::Int(20), "#REF!"),
        ] {
            assert_eq!(
                skipped_among_goals(row(6, 0, [name, current, target])),
                [format!("Savings!A7: name is not text: {shown}")]
            );
        }
    }

    #[test]
    fn a_goal_row_with_figures_and_a_blank_name_is_listed_as_skipped() {
        for blank in blanks() {
            for (current, target) in [
                (Data::Int(10), Data::Int(20)),
                (Data::Int(10), Data::Empty),
                (Data::Empty, Data::Int(20)),
            ] {
                assert_eq!(
                    skipped_among_goals(row(6, 0, [blank.clone(), current, target])),
                    ["Savings!A7: missing name"]
                );
            }
        }
    }

    /// The first pair is a goal typed as text and the second a repeated header
    /// row, which nothing here can tell apart.
    #[test]
    fn a_goal_row_with_text_and_no_readable_figure_is_listed_as_skipped() {
        for (current, target, expected) in [
            (
                text("$10"),
                text("$20"),
                "Savings!B7: current value is not a number: \"$10\"",
            ),
            (
                text("Current"),
                text("Goal"),
                "Savings!B7: current value is not a number: \"Current\"",
            ),
            (
                Data::Empty,
                text("$20"),
                "Savings!C7: goal is not a number: \"$20\"",
            ),
        ] {
            assert_eq!(
                skipped_among_goals(row(6, 0, [text("Gamma"), current, target])),
                [expected]
            );
        }
    }

    #[test]
    fn a_goal_row_with_one_figure_beside_a_blank_is_listed_as_skipped() {
        for blank in blanks() {
            for (current, target, expected) in [
                (Data::Int(10), blank.clone(), "Savings!C7: missing goal"),
                (blank, Data::Int(20), "Savings!B7: missing current value"),
            ] {
                assert_eq!(
                    skipped_among_goals(row(6, 0, [text("Gamma"), current, target])),
                    [expected]
                );
            }
        }
    }

    #[test]
    fn a_heading_or_a_blank_row_in_the_goal_block_is_not_listed_as_skipped() {
        for blank in blanks() {
            for name in [text("Someday"), Data::Int(2027), blank.clone()] {
                assert_eq!(
                    skipped_among_goals(row(6, 0, [name, blank.clone(), blank.clone()])),
                    [""; 0]
                );
            }
        }
    }

    /// Ending the scan here would drop this bucket and every one below it.
    #[test]
    fn a_blank_bucket_name_beside_a_filled_figure_is_refused_naming_the_cells() {
        for blank in blanks() {
            for (current, target, beside) in [
                (Data::Int(50), Data::Int(75), "Savings!J7 holding 50"),
                (Data::Empty, Data::Int(75), "Savings!K7 holding 75"),
                (text("$50"), Data::Empty, "Savings!J7 holding \"$50\""),
                (
                    Data::Error(CellErrorType::Ref),
                    Data::Empty,
                    "Savings!J7 holding #REF!",
                ),
            ] {
                let mut cells = row(5, 8, [text("Alpha"), Data::Int(100), Data::Int(200)]);
                cells.extend(row(6, 8, [blank.clone(), current, target]));
                cells.extend(row(7, 8, [text("Beta"), Data::Int(25), Data::Int(75)]));

                assert_eq!(
                    refusal(cells),
                    format!(
                        "Savings row 7 is half a bucket: Savings!I7 has no name, beside {beside}"
                    )
                );
            }
        }
    }

    #[test]
    fn a_row_blank_in_all_three_bucket_columns_ends_the_scan() {
        for blank in blanks() {
            let mut cells = row(5, 8, [text("Alpha"), Data::Int(100), Data::Int(200)]);
            cells.extend(row(6, 8, [blank.clone(), blank.clone(), blank]));
            cells.extend(row(7, 8, [Data::Empty, Data::Int(999), Data::Int(999)]));

            assert_eq!(
                import_cells(cells).unwrap(),
                [("Alpha".to_string(), Cents::from_dollars(100))]
            );
        }
    }

    fn date(serial: f64) -> Data {
        Data::DateTime(ExcelDateTime::new(
            serial,
            ExcelDateTimeType::DateTime,
            false,
        ))
    }

    /// The recurring block's header, `cells` on row 3 under it, and an entry
    /// on row 4 that has to come in past them: what is imported, and what is
    /// listed as skipped.
    fn import_recurring(cells: [Data; 3]) -> Result<(Vec<String>, Vec<String>)> {
        let mut sheet = row(1, 14, [text("Annual Goals"), text("Date"), text("Amount")]);
        sheet.extend(row(2, 14, cells));
        sheet.extend(row(3, 14, [text("Tires"), date(46246.0), Data::Int(75)]));

        let db = crate::db::open_in_memory().unwrap();
        let (_, report) = import_into(&db, sheet)?;
        let mut names: Vec<_> = recurring_goal::list(&db)?
            .into_iter()
            .map(|e| e.name)
            .collect();
        names.sort();
        Ok((names, report.skipped))
    }

    #[test]
    fn a_recurring_goal_cell_that_is_filled_but_cannot_be_read_is_refused_naming_it() {
        let error = || Data::Error(CellErrorType::Ref);
        for (due, amount, expected) in [
            (
                text("March"),
                Data::Int(50),
                "Savings!P3 is not a date: \"March\"",
            ),
            (
                Data::Float(46246.0),
                Data::Int(50),
                "Savings!P3 is not a date: 46246",
            ),
            (error(), Data::Int(50), "Savings!P3 is not a date: #REF!"),
            (error(), Data::Empty, "Savings!P3 is not a date: #REF!"),
            (
                date(46246.0),
                text("$50"),
                "Savings!Q3 is not a number: \"$50\"",
            ),
            (date(46246.0), error(), "Savings!Q3 is not a number: #REF!"),
        ] {
            match import_recurring([text("Gifts"), due, amount]) {
                Err(err) => assert_eq!(format!("{err:#}"), expected),
                Ok(held) => panic!("imported without a word, holding {held:?}"),
            }
        }
    }

    /// Titles over the columns and an entry typed wholly as text look the
    /// same, so neither stops the import and neither goes unsaid.
    #[test]
    fn a_recurring_goal_row_of_text_alone_is_listed_as_skipped() {
        for (due, amount) in [("Date", "Amount"), ("March", "$50")] {
            assert_eq!(
                import_recurring([text("Gifts"), text(due), text(amount)]).unwrap(),
                (
                    vec!["Tires".to_string()],
                    vec![format!("Savings!P3: unreadable date: {due:?}")]
                )
            );
        }
    }

    #[test]
    fn a_recurring_goal_with_a_blank_date_or_amount_is_skipped() {
        for blank in blanks() {
            for (due, amount, expected) in [
                (blank.clone(), blank.clone(), None),
                (date(0.0), blank.clone(), None),
                (
                    date(46246.0),
                    blank.clone(),
                    Some("Savings!Q3: missing amount"),
                ),
                (
                    blank.clone(),
                    Data::Int(50),
                    Some("Savings!P3: missing date"),
                ),
                (date(0.0), Data::Int(50), Some("Savings!P3: missing date")),
                (
                    text("Date"),
                    blank.clone(),
                    Some("Savings!P3: unreadable date: \"Date\""),
                ),
                (blank, text("Amount"), Some("Savings!P3: missing date")),
                (date(0.0), text("Amount"), Some("Savings!P3: missing date")),
            ] {
                assert_eq!(
                    import_recurring([text("Gifts"), due, amount]).unwrap(),
                    (
                        vec!["Tires".to_string()],
                        expected.into_iter().map(str::to_string).collect()
                    )
                );
            }
        }
    }

    /// The date or amount cannot be read either in the last two, where nothing
    /// says the row is an entry, so it is listed rather than refused.
    #[test]
    fn a_recurring_goal_whose_name_is_not_text_is_listed_as_skipped_showing_what_it_holds() {
        let error = || Data::Error(CellErrorType::Ref);
        for (name, due, amount, shown) in [
            (Data::Float(2027.0), date(46246.0), Data::Int(50), "2027"),
            (error(), date(46246.0), Data::Int(50), "#REF!"),
            (Data::Int(7), date(46246.0), Data::Empty, "7"),
            (Data::Int(7), date(0.0), Data::Int(50), "7"),
            (Data::Int(7), text("March"), text("$50"), "7"),
            (error(), error(), Data::Int(50), "#REF!"),
            (error(), Data::Empty, error(), "#REF!"),
        ] {
            assert_eq!(
                import_recurring([name, due, amount]).unwrap(),
                (
                    vec!["Tires".to_string()],
                    vec![format!("Savings!O3: name is not text: {shown}")]
                )
            );
        }
    }

    #[test]
    fn a_recurring_goal_with_a_date_or_an_amount_and_a_blank_name_is_listed_as_skipped() {
        for blank in blanks() {
            for (due, amount) in [
                (date(46246.0), Data::Int(50)),
                (date(46246.0), Data::Empty),
                (Data::Empty, Data::Int(50)),
                (text("March"), Data::Empty),
                (Data::Empty, Data::Error(CellErrorType::Ref)),
            ] {
                assert_eq!(
                    import_recurring([blank.clone(), due, amount]).unwrap(),
                    (
                        vec!["Tires".to_string()],
                        vec!["Savings!O3: missing name".to_string()]
                    )
                );
            }
        }
    }

    #[test]
    fn a_heading_or_a_blank_row_among_the_recurring_goals_is_not_listed_as_skipped() {
        for blank in blanks() {
            for name in [text("Someday"), Data::Int(2027), blank.clone()] {
                for due in [blank.clone(), date(0.0)] {
                    assert_eq!(
                        import_recurring([name.clone(), due, blank.clone()]).unwrap(),
                        (vec!["Tires".to_string()], vec![])
                    );
                }
            }
        }
    }

    #[test]
    fn nothing_above_the_first_cadence_header_is_listed_as_skipped() {
        let mut sheet = row(0, 14, [Data::Int(2027), date(46246.0), Data::Int(5)]);
        sheet.extend(row(1, 14, [Data::Empty, text("Total"), Data::Int(5)]));
        sheet.extend(row(2, 14, [text("Notes"), Data::Empty, Data::Int(5)]));
        sheet.extend(row(
            3,
            14,
            [text("Annual Goals"), Data::Empty, Data::Int(5)],
        ));

        let db = crate::db::open_in_memory().unwrap();
        let (_, report) = import_into(&db, sheet).unwrap();

        assert_eq!(report.recurring_goals, 0);
        assert_eq!(report.skipped, [""; 0]);
    }

    /// Nothing above the first cadence header is part of the block, and a
    /// cadence header's own titles are not an entry's cells.
    #[test]
    fn recurring_goals_are_read_from_under_a_cadence_header_only() {
        let mut sheet = row(0, 14, [text("Notes"), text("anything"), Data::Int(5)]);
        sheet.extend(row(
            1,
            14,
            [text("Biannual Goals"), text("Date"), Data::Int(5)],
        ));
        sheet.extend(row(2, 14, [text("Tires"), date(46246.0), Data::Int(75)]));

        let db = crate::db::open_in_memory().unwrap();
        import_into(&db, sheet).unwrap();

        let entries = recurring_goal::list(&db).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Tires");
        assert_eq!(entries[0].month, 8);
        assert_eq!(entries[0].cadence, Cadence::Biennial);
    }
}
