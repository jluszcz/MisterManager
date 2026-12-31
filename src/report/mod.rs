//! The standing HTML report: what the screens show, as one page a phone can
//! open -- the Overview, both ledgers, Savings, Planning, Funds and
//! Retirement, each a tab of it.
//!
//! `Snapshot` reads everything in one pass; `view` is what the page's script
//! is handed, every decision already made; `html` builds that payload per tab
//! and puts it in `finance-utils`' shell beside `report.js`, which draws it,
//! and `report.css`. `write` minifies the page on the way to the disk, so
//! what a test asserts against and what a phone downloads are the same page
//! in two forms.

pub mod html;
pub mod view;

use crate::account_label::Account;
use crate::allocation::{Class, Held, SummaryRow};
use crate::calc;
use crate::calc::planning::PlanSettings;
use crate::db::account::Kind;
use crate::db::{Db, account, bill, fund_mix, holding, txn};
use crate::goal as goal_engine;
use crate::money::Cents;
use crate::overview::Overview;
use crate::plan;
use crate::plan_rows;
use crate::projection;
use crate::reading::Reading;
use crate::savings;
use crate::transfer;
use anyhow::Result;
use chrono::{DateTime, Local, NaiveDate};
use std::collections::HashMap;
use std::path::Path;

/// One container's goals and its unallocated remainder.
pub struct Container {
    pub account: Account,
    pub rows: Vec<Goal>,
    pub excess: Cents,
}

/// One Savings row and the allocations its balance is the sum of -- what the
/// screen's `Enter` opens, read up front because a page cannot ask later.
///
/// `earlier` and `history` together are every allocation the goal has, so
/// they still foot to the balance beside its name.
pub struct Goal {
    pub row: savings::Row,
    /// The allocations dated before [`HISTORY_MONTHS`] reaches, as one line.
    pub earlier: Option<Earlier>,
    /// Oldest first, as `goal::allocations` reads them: from the first day
    /// [`HISTORY_MONTHS`] reaches on, or every one of them when `earlier` is
    /// `None`.
    pub history: Vec<crate::db::goal::Allocation>,
}

/// Every allocation a goal's history on the page does not list row by row,
/// summed -- the ledgers drop such rows outright, but a history foots to a
/// balance and so cannot.
pub struct Earlier {
    /// The first day the history lists row by row; everything summed here
    /// is dated before it.
    pub before: NaiveDate,
    pub count: usize,
    pub cents: Cents,
}

/// The portfolio's look-through, the age rule it is read against, and the
/// same pair again per investment account.
///
/// `crate::allocation::Allocation` is the apportioning itself and this is
/// what a tab needs beside it: the targeted rows already resolved, and the
/// accounts stacked, since a page has no `Tab` to cycle one at a time with.
pub struct Allocation {
    /// Every holding in every investment account, apportioned by class.
    pub lookthrough: crate::allocation::Allocation,
    /// The three targeted classes as `Target`/`Actual`/`Δ`, or nothing at
    /// all when there is no composition to read them against -- the state
    /// every database starts in, and the one the tab answers with a sentence
    /// rather than a table of dashes.
    pub summary: Vec<SummaryRow>,
    /// One section per investment account holding something, in
    /// `account::list_by_kind`'s order.
    ///
    /// An account holding nothing is left out. The screen's `Tab` cycle
    /// still reaches it, because a filter has to be able to say "this one",
    /// but a heading over an empty table costs a phone a screen height to
    /// say the same.
    pub accounts: Vec<AccountAllocation>,
}

/// One investment account's own look-through, and the holdings behind it.
///
/// Both halves, because `Tab` on the screen narrows the summary and the list
/// together: a section carrying only the list would be a spelling of half of
/// what the screen does.
pub struct AccountAllocation {
    pub account: Account,
    pub lookthrough: crate::allocation::Allocation,
    pub summary: Vec<SummaryRow>,
    pub holdings: Vec<Holding>,
}

/// One holding, as the Funds tab reads it. The account is the section
/// heading's to name.
pub struct Holding {
    pub ticker: String,
    pub balance: Cents,
    /// The filing this fund's composition was read out of, and `None`
    /// exactly when there is no composition on record -- which is also
    /// exactly what puts the holding outside the summary above it. The tab
    /// states only the oldest of these, once.
    pub as_of: Option<NaiveDate>,
}

/// One ledger's rows, grouped into the months the page's filter switches
/// between.
///
/// The [`HISTORY_MONTHS`] before the current one, the current one, and
/// every month after it -- see that constant for why the page stops there.
pub struct Ledger {
    pub kind: Kind,
    pub months: Vec<LedgerMonth>,
    /// The month `today` falls in, as a `months` key. Not necessarily one of
    /// them: a ledger with nothing yet entered this month has no such group,
    /// and the filter falls back to showing all of them.
    pub current: String,
}

/// One month of one ledger.
pub struct LedgerMonth {
    /// `2026-08`. What the filter addresses this month by, never shown.
    pub key: String,
    /// `Aug 2026`, what the dropdown shows -- `tui::ledger::Window::label`'s
    /// wording for a single-month window.
    pub label: String,
    pub rows: Vec<LedgerRow>,
}

/// A transaction as the ledger screen draws it: date, account, description,
/// amount, and whether it is still in the future.
pub struct LedgerRow {
    pub date: NaiveDate,
    pub account: Account,
    pub description: String,
    /// As stored -- cash signed naturally, credit signed as debt, the way
    /// each screen matches its own sheet. Only the Overview negates.
    pub cents: Cents,
    pub future: bool,
}

/// The Planning screen's figures, or the reason there are none.
///
/// A plan that cannot resolve is an ordinary state -- a database with no
/// account in the `Checking` band has one -- and the screen renders the
/// message in place of the waterfall. The page does the same rather than
/// failing the whole report over one tab.
pub enum Planning {
    Unresolvable(String),
    Resolved(Box<PlanView>),
}

pub struct PlanView {
    pub settings: PlanSettings,
    pub plan: crate::calc::planning::Plan,
    pub housing: Vec<plan_rows::Bill>,
    pub other_bills: Vec<plan_rows::Bill>,
    /// The transfers, or why they cannot be resolved. Separate from the
    /// waterfall above: a dangling destination key stops the money moving
    /// without making any figure above it wrong.
    pub transfers: Result<Vec<plan_rows::Transfer>, String>,
    /// What the goals the plug spreads over ask of the payday the plan covers,
    /// summed -- `plan::measured_asks`. The figure the Goals line is measured
    /// against, and the same one the Planning screen measures it against.
    pub spread_ask_total: Cents,
    /// What the same goals cost a paycheck at a level rate --
    /// `transfer::Asks::level`, or `None` when the asks could not be read.
    pub goals_level: Option<Cents>,
    /// The waterfall constants the owner has marked as biweekly expenses.
    pub expense_constants: Vec<plan_rows::Target>,
    /// The active split profile's name, which heads the Split block.
    pub split_profile: String,
    pub names: crate::plan_line::Names,
}

/// Everything the report draws, read in one pass.
pub struct Snapshot {
    /// Wall time, not `--today`. How old the page is, is a fact about the
    /// clock -- the same reason the backup schedule reads `Utc::now`.
    pub generated_at: DateTime<Local>,
    pub overview: Overview,
    pub cash: Ledger,
    pub credit: Ledger,
    pub containers: Vec<Container>,
    pub planning: Planning,
    pub allocation: Allocation,
    pub retirement: crate::retirement::Retirement,
    /// The Retirement tab's two charts across the whole history, or `None`
    /// before anything is recorded.
    pub charts: Option<crate::balance_history::Charts>,
}

/// How many whole months before the current one each ledger tab and each
/// goal's history carries row by row.
///
/// The ledgers are nearly the whole page, and the page crosses a sync folder
/// on every write, so carrying every row there is would grow it by a month
/// of rows each month for as long as the database lives. What the page is
/// opened to check is the month being lived in and the ones just behind it;
/// anything older is on the screen, where `[` reaches it. Every future row is
/// kept, being the projection the Overview's figures are quoted from. A
/// goal's older allocations are summed into one [`Earlier`] line rather than
/// dropped, since its history has to foot to its balance.
const HISTORY_MONTHS: i32 = 3;

/// The first day [`HISTORY_MONTHS`] reaches back to from `today`.
fn history_start(today: NaiveDate) -> NaiveDate {
    calc::Month::of(today).shifted(-HISTORY_MONTHS).first_day()
}

/// A goal's allocations, those before `from` summed into one line.
///
/// A single such allocation is left as itself: one line in place of one
/// line saves nothing, and would hide its date and note for no reason.
fn split_history(
    mut allocations: Vec<crate::db::goal::Allocation>,
    from: NaiveDate,
) -> (Option<Earlier>, Vec<crate::db::goal::Allocation>) {
    // `goal::allocations` reads oldest first, so the older ones are a prefix.
    let split = allocations.partition_point(|a| a.date < from);
    if split < 2 {
        return (None, allocations);
    }
    let history = allocations.split_off(split);
    let earlier = Earlier {
        before: from,
        count: allocations.len(),
        cents: allocations.iter().fold(Cents::ZERO, |sum, a| sum + a.cents),
    };
    (Some(earlier), history)
}

/// One ledger's recent and future rows, grouped by month.
///
/// The grouping leans on `txn::list` returning rows in date order: a month
/// ends where the next key differs, so nothing sorts twice.
fn ledger(db: &Db, accounts: &[account::Account], kind: Kind, today: NaiveDate) -> Result<Ledger> {
    let current = today.format("%Y-%m").to_string();
    let Some((_, to)) = txn::date_range(db)? else {
        return Ok(Ledger {
            kind,
            months: Vec::new(),
            current,
        });
    };
    let from = history_start(today);
    let filter = txn::Filter {
        kind,
        account_id: None,
        from,
        to,
    };
    let mut months: Vec<LedgerMonth> = Vec::new();
    for t in txn::list(db, &filter)? {
        let key = t.date.format("%Y-%m").to_string();
        if months.last().is_none_or(|m| m.key != key) {
            months.push(LedgerMonth {
                label: t.date.format("%b %Y").to_string(),
                key,
                rows: Vec::new(),
            });
        }
        months
            .last_mut()
            .expect("a month was just pushed if there was none")
            .rows
            .push(LedgerRow {
                date: t.date,
                account: Account::named(accounts, t.account_id),
                description: t.description,
                cents: t.cents,
                future: t.date > today,
            });
    }
    Ok(Ledger {
        kind,
        months,
        current,
    })
}

/// The three targeted classes over one look-through, or none at all when
/// there is nothing to look through.
///
/// Absent rather than zeroed, exactly as `tui::fund::Funds::summary_row` is
/// absent: a portfolio nobody has fetched a mix for holds an *unknown* share
/// of bonds, and a table of zeroes against the age rule's targets would
/// report it as the worst-allocated portfolio on record.
fn summary(
    lookthrough: &crate::allocation::Allocation,
    targets: calc::fund::Targets,
) -> Vec<SummaryRow> {
    if lookthrough.slices.is_empty() {
        return Vec::new();
    }
    Class::ALL
        .iter()
        .map(|class| SummaryRow::new(*class, &lookthrough.slices, targets))
        .collect()
}

/// Every investment account's holdings, apportioned by class -- each account
/// on its own, and all of them together.
///
/// The whole portfolio is apportioned over the same holdings the sections
/// are, rather than summed out of them: a weighted average of six shares is
/// the apportioning again in a form that can round differently, and one
/// portfolio may not have two compositions.
///
/// The mixes are read once, by ticker, for the reason the screen reads them
/// that way: a fund's composition is a property of the fund, so one fetch
/// prices every account holding it.
fn allocation_view(db: &Db, today: NaiveDate, accounts: &[account::Account]) -> Result<Allocation> {
    let targets = crate::fund::targets_from_db(db, today)?;
    let mut mixes: HashMap<String, fund_mix::Mix> = HashMap::new();
    for ticker in holding::tickers(db)? {
        if let Some(mix) = fund_mix::for_ticker(db, &ticker)? {
            mixes.insert(ticker, mix);
        }
    }

    let mut sections = Vec::new();
    let mut portfolio: Vec<Held<'_>> = Vec::new();
    for account in account::list_by_kind(db, Kind::Investment)? {
        let holdings = holding::list_for_account(db, account.id)?;
        if holdings.is_empty() {
            continue;
        }
        let balance = holdings.iter().map(|h| h.balance).sum();
        let held: Vec<Held<'_>> = holdings
            .iter()
            .map(|h| Held {
                balance: h.balance,
                treatment: account.tax_treatment,
                tax_free: account.tax_free_share(balance),
                mix: mixes.get(&h.ticker).map(|m| m.slices.as_slice()),
            })
            .collect();
        portfolio.extend(held.iter().copied());
        let lookthrough = crate::allocation::apportion(&held);
        sections.push(AccountAllocation {
            account: Account::named(accounts, account.id),
            summary: summary(&lookthrough, targets),
            lookthrough,
            holdings: holdings
                .into_iter()
                .map(|h| Holding {
                    as_of: mixes.get(&h.ticker).map(|m| m.report_date),
                    ticker: h.ticker,
                    balance: h.balance,
                })
                .collect(),
        });
    }

    let lookthrough = crate::allocation::apportion(&portfolio);
    Ok(Allocation {
        summary: summary(&lookthrough, targets),
        lookthrough,
        accounts: sections,
    })
}

/// The waterfall, its bills, and the transfers it would write.
///
/// `adhoc` and not `App::adhoc`: `Excess (Actual)` *is* the checking balance
/// at that date, so the figure here has to be quoted at the same day the
/// Overview's Paycheck-Eve column is.
fn plan_view(db: &Db, today: NaiveDate, adhoc: NaiveDate) -> Result<PlanView> {
    let settings = plan::settings_from_db(db)?;
    let plan = plan::compute_from_db(db, &settings, today, adhoc)?;
    let periods = settings.periods_per_year;
    let bills = |category| -> Result<Vec<plan_rows::Bill>> {
        bill::list(db, category)?
            .into_iter()
            .map(|b| {
                Ok(plan_rows::Bill {
                    id: b.id,
                    label: b.label,
                    monthly: b.cents,
                    biweekly: calc::biweekly(b.cents, periods)?,
                    counts_as_expense: b.counts_as_expense,
                })
            })
            .collect()
    };
    // The asks are read on their own, exactly as `App::planning_view` reads
    // them and for the reason it does: the payday `Unmet Asks` exists for is
    // the one where every line is zero, which is the payday `transfer::plan`
    // refuses outright, so asks chained to that call would go silent on the
    // one state they are drawn outside the block to reach.
    //
    // Not propagated, because a failure of that read is an annotation that cannot be
    // made rather than a tab that cannot be drawn: a taxed goal with no rate
    // on record trips the strict target reader and would take the whole tab
    // down -- and it is reachable, since `plan` never touches that reader
    // when the plug is zero and so returns `Ok` where this call does not.
    // The read just made, handed on rather than made again: `plan` resolves
    // the plug's container off exactly these goals. A read that failed hands
    // over nothing and leaves `plan` to fail on its own terms.
    //
    // The settings `measured_asks` reads are propagated: one that will not
    // parse is a corrupt database.
    let asks = crate::recurring_txn::paydays(db, today, periods)
        .and_then(|paydays| transfer::spread_asks(db, today, paydays));
    let spread_ask_total = plan::measured_asks(db, today, asks.as_ref().ok())?;
    // Kept apart from zero, unlike the total above: this feeds a sum that is
    // drawn either way, so a failed read has to be said on it.
    let goals_level = asks.as_ref().ok().map(transfer::Asks::level);
    let transfers = match transfer::plan(db, &plan.lines, asks.as_ref().ok()) {
        Ok(rows) => Ok(plan_rows::transfers(&rows)),
        Err(e) => Err(format!("{e:#}")),
    };
    Ok(PlanView {
        housing: bills(bill::Category::Housing)?,
        other_bills: bills(bill::Category::Other)?,
        settings,
        plan,
        transfers,
        spread_ask_total,
        goals_level,
        expense_constants: plan::expense_constants(db)?,
        split_profile: crate::db::split_profile::active(db)?.name,
        names: crate::plan_line::Names::load(db)?,
    })
}

impl Snapshot {
    pub fn load(db: &Db, today: NaiveDate, generated_at: DateTime<Local>) -> Result<Snapshot> {
        // The canonical dates, never `App::adhoc`. The scrub is a hypothetical
        // the owner left a cursor on, it persists nothing, and a report that
        // inherited it would quote a day nobody asked about.
        let dates = projection::dates(db, today)?;
        let accounts = account::list(db)?;
        let periods_per_year =
            crate::db::setting::get_or(db, crate::db::setting::key::PAY_PERIODS_PER_YEAR, 26)?;
        // `Reading::Tolerant`, for the reason the plan section below catches
        // `transfer::plan`'s error rather than propagating it: a page cannot
        // decline to draw itself, and a report is the copy read on a phone
        // with nothing to fix the database from.
        let all = savings::rows(
            goal_engine::all_with_balances(db, Reading::Tolerant)?,
            &accounts,
            today,
            crate::recurring_txn::paydays(db, today, periods_per_year)?,
        )?;

        let history_from = history_start(today);
        let containers = savings::containers_with_excess(db)?
            .into_iter()
            .map(|(id, excess)| {
                let rows = all
                    .iter()
                    .filter(|r| r.container.id() == id)
                    .map(|r| {
                        let (earlier, history) = split_history(
                            crate::db::goal::allocations(db, r.goal_id)?,
                            history_from,
                        );
                        Ok(Goal {
                            row: r.clone(),
                            earlier,
                            history,
                        })
                    })
                    .collect::<Result<_>>()?;
                Ok(Container {
                    account: Account::named(&accounts, id),
                    rows,
                    excess,
                })
            })
            .collect::<Result<_>>()?;

        Ok(Snapshot {
            generated_at,
            overview: Overview::load(db, dates)?,
            cash: ledger(db, &accounts, Kind::Cash, today)?,
            credit: ledger(db, &accounts, Kind::Credit, today)?,
            containers,
            planning: match plan_view(db, today, dates.adhoc) {
                Ok(view) => Planning::Resolved(Box::new(view)),
                Err(e) => Planning::Unresolvable(format!("{e:#}")),
            },
            allocation: allocation_view(db, today, &accounts)?,
            retirement: crate::retirement::load(db, today)?,
            charts: crate::balance_history::Charts::whole(&crate::balance_history::load(
                db, today,
            )?),
        })
    }
}

/// The one name the report is ever written under. A phone bookmark that
/// changed would be a bookmark nobody could keep.
pub const FILE_NAME: &str = "Money.html";

pub use jluszcz_finance_utils::report::{Outcome, Written};

/// The page as `html::page` writes it, for the day `today` quotes.
fn render(db: &Db, today: NaiveDate) -> Result<String> {
    Ok(html::page(&Snapshot::load(db, today, Local::now())?))
}

/// Write the report into `dir`, whatever the config says.
///
/// The half `mm report` calls: being asked for is what the `[report]` section
/// is for the quit path, so this one has no "off" to return.
pub fn write(db: &Db, dir: &Path, today: NaiveDate) -> Result<Written> {
    jluszcz_finance_utils::report::write(dir, FILE_NAME, &render(db, today)?)
}

/// Write the report on quit, if this run is one that should.
///
/// `demo` skips before anything is queried. `crate::demo::install` sets a
/// thread-local flag that is still set when `main` regains control, so a
/// report written under it would be a page of scrambled figures overwriting
/// the one file that cannot be regenerated without quitting an ordinary
/// session.
///
/// The skip is the whole of the guard. The page's *figures* are formatted
/// off `Cents` directly rather than through `demo::figure`, but its account
/// names and transaction descriptions go through `account_label::Account` and
/// `description::render`, which mask where the text becomes a display and are
/// shared with the screens. So a page written with the mask installed would
/// come out as real figures beside pseudonymous names -- worse than either --
/// and there is no second line of defence to fall back on.
pub fn write_if_enabled(
    db: &Db,
    cfg: &crate::config::Config,
    today: NaiveDate,
    demo: bool,
) -> Result<Outcome> {
    jluszcz_finance_utils::report::write_if_enabled(
        cfg.report.as_ref(),
        demo,
        FILE_NAME,
        today,
        db.wrote_rows(),
        || render(db, today),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use std::path::{Path, PathBuf};

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mistermanager_report_{label}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn configured(dir: &Path) -> config::Config {
        toml::from_str(&format!(
            "[report]\ndir = {:?}\n",
            dir.display().to_string()
        ))
        .unwrap()
    }

    fn seeded() -> Db {
        let db = crate::db::open_in_memory().unwrap();
        account::insert(&db, "CHK", "Everyday", account::Kind::Cash, 0, None).unwrap();
        db
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 8, 21).unwrap()
    }

    /// What reaches the disk is minified, and the minifier lowercases the
    /// doctype -- so the case `html::page` spells it in says nothing about
    /// the file, and a test that asserted on it would be reading the source
    /// rather than the page.
    fn is_the_page(text: &str) -> bool {
        text.to_ascii_lowercase().starts_with("<!doctype html>")
    }

    /// Two investment accounts holding something, one holding nothing, and a
    /// fund nobody has fetched a filing for. Every figure invented; see
    /// `AGENTS.md`.
    fn with_holdings() -> Db {
        use crate::db::fund_mix::{AssetClass, Slice};
        let db = seeded();
        let insert = |code: &str, name: &str| {
            account::insert(
                &db,
                code,
                name,
                Kind::Investment,
                0,
                Some(account::TaxTreatment::Taxable),
            )
            .unwrap()
        };
        let brokerage = insert("BRK", "Holdings");
        let retirement = insert("RET", "Long Haul");
        insert("HSA", "Health Pot");

        holding::insert(&db, brokerage, "USM", Cents::from_dollars(6_000)).unwrap();
        holding::insert(&db, brokerage, "UNC", Cents::from_dollars(2_000)).unwrap();
        holding::insert(&db, retirement, "USB", Cents::from_dollars(2_000)).unwrap();
        let filed = NaiveDate::from_ymd_opt(2026, 6, 30).unwrap();
        let whole = |class| {
            vec![Slice {
                class,
                weight: crate::rate::BasisPoints::ONE,
            }]
        };
        let named = |t| Some(crate::test_support::fund_name(t));
        fund_mix::set_for_ticker(&db, "USM", filed, named("USM"), &whole(AssetClass::UsStock))
            .unwrap();
        fund_mix::set_for_ticker(&db, "USB", filed, named("USB"), &whole(AssetClass::UsBond))
            .unwrap();
        db
    }

    /// The portfolio is apportioned over the same holdings the sections are,
    /// so the two cannot round to different compositions -- and an account
    /// holding nothing is left out rather than drawn as a heading over an
    /// empty table.
    #[test]
    fn the_look_through_is_read_per_account_and_over_the_whole_portfolio() {
        use crate::allocation::weight;
        use crate::db::fund_mix::AssetClass;
        use crate::rate::BasisPoints;

        let db = with_holdings();
        let accounts = account::list(&db).unwrap();
        let view = allocation_view(&db, today(), &accounts).unwrap();

        // $6,000 of stock and $2,000 of bonds priced, out of $10,000 held.
        assert_eq!(
            weight(&view.lookthrough.slices, AssetClass::UsStock),
            BasisPoints(7_500)
        );
        assert_eq!(
            weight(&view.lookthrough.slices, AssetClass::UsBond),
            BasisPoints(2_500)
        );
        assert_eq!(
            view.lookthrough.coverage().as_deref(),
            Some("2 of 3 holdings")
        );

        let sections: Vec<String> = view
            .accounts
            .iter()
            .map(|a| a.account.render_with(|text, _| text.to_string()))
            .collect();
        assert_eq!(
            sections,
            ["Holdings", "Long Haul"],
            "an account holding nothing drew a section"
        );
        // The bond account holds one fund and all of it is bonds, where the
        // portfolio above is a quarter bonds.
        assert_eq!(
            weight(&view.accounts[1].lookthrough.slices, AssetClass::UsBond),
            BasisPoints::ONE
        );
        assert_eq!(view.accounts[1].lookthrough.coverage(), None);
        assert_eq!(view.accounts[0].holdings.len(), 2);
        assert!(
            view.accounts[0].holdings.iter().any(|h| h.as_of.is_none()),
            "the unfetched fund came back with a filing date"
        );
    }

    /// A summary with no composition behind it is no summary at all, rather
    /// than three zeroes measured against the age rule's targets.
    #[test]
    fn a_portfolio_with_no_filing_on_record_carries_no_summary_rows() {
        let db = seeded();
        let account = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            0,
            Some(account::TaxTreatment::Taxable),
        )
        .unwrap();
        holding::insert(&db, account, "UNC", Cents::from_dollars(1_000)).unwrap();
        let view = allocation_view(&db, today(), &account::list(&db).unwrap()).unwrap();

        assert!(view.summary.is_empty(), "a summary over nothing");
        assert_eq!(view.accounts.len(), 1, "the holdings went missing with it");
        assert!(view.accounts[0].summary.is_empty());
    }

    /// The grouping leans on `txn::list` returning rows in date order, so a
    /// month that came back split in two would mean the query stopped
    /// sorting -- and the page would then carry the same month twice, each
    /// half under its own dropdown entry.
    #[test]
    fn a_ledger_groups_its_rows_into_one_entry_per_month_oldest_first() {
        let db = seeded();
        let account = account::list(&db).unwrap()[0].id;
        let write = |date: NaiveDate, description: &str| {
            crate::db::txn::insert(
                &db,
                &crate::db::txn::NewTxn {
                    date,
                    cents: Cents::from_dollars(10),
                    account_id: account,
                    description: description.to_string(),
                    recurring_txn_id: None,
                },
            )
            .unwrap();
        };
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        // Out of date order, and July straddling August, so the grouping is
        // doing the work rather than the insert order.
        write(day(8, 3), "second");
        write(day(7, 14), "first");
        write(day(8, 28), "third");

        let ledger = ledger(&db, &account::list(&db).unwrap(), Kind::Cash, today()).unwrap();

        let months: Vec<&str> = ledger.months.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(months, ["2026-07", "2026-08"], "months out of order");
        assert_eq!(ledger.months[0].label, "Jul 2026");
        let august: Vec<&str> = ledger.months[1]
            .rows
            .iter()
            .map(|r| r.description.as_str())
            .collect();
        assert_eq!(august, ["second", "third"], "rows out of order");
        // `today` is the 21st, so the 28th has not happened yet.
        assert!(
            !ledger.months[1].rows[0].future,
            "a past row read as future"
        );
        assert!(ledger.months[1].rows[1].future, "a future row read as past");
    }

    /// The page carries the three months behind the current one, the
    /// current one, and everything ahead of it: a row older than that is
    /// the screen's to show, and a future row is the projection the
    /// Overview quotes from, however far out it is.
    #[test]
    fn a_ledger_carries_three_trailing_months_and_every_future_one() {
        let db = seeded();
        let account = account::list(&db).unwrap()[0].id;
        let write = |date: NaiveDate| {
            crate::db::txn::insert(
                &db,
                &crate::db::txn::NewTxn {
                    date,
                    cents: Cents::from_dollars(10),
                    account_id: account,
                    description: String::new(),
                    recurring_txn_id: None,
                },
            )
            .unwrap();
        };
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // `today` is in August, so May is the oldest month kept and April's
        // last day is the newest row dropped.
        write(day(2026, 4, 30));
        write(day(2026, 5, 1));
        write(day(2026, 8, 3));
        write(day(2027, 3, 9));

        let ledger = ledger(&db, &account::list(&db).unwrap(), Kind::Cash, today()).unwrap();

        let months: Vec<&str> = ledger.months.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(months, ["2026-05", "2026-08", "2027-03"]);
    }

    /// A goal's history is cut where the ledgers are, and what falls before
    /// the cut is summed rather than dropped -- so the page still foots to
    /// the balance. One allocation alone before the cut is left as itself.
    #[test]
    fn a_goals_allocations_before_the_ledgers_cut_are_summed_into_one_line() {
        let allocation = |id, date, dollars| crate::db::goal::Allocation {
            id: crate::db::AllocationId(id),
            goal_id: crate::db::GoalId(1),
            date,
            cents: Cents::from_dollars(dollars),
            note: None,
        };
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // `today` is in August, so May's first is the first day listed.
        let from = history_start(today());
        assert_eq!(from, day(2026, 5, 1));

        let (earlier, history) = split_history(
            vec![
                allocation(1, day(2025, 12, 1), 100),
                allocation(2, day(2026, 4, 30), 50),
                allocation(3, day(2026, 5, 1), 25),
            ],
            from,
        );
        let earlier = earlier.expect("nothing was summed");
        assert_eq!(
            (earlier.before, earlier.count, earlier.cents),
            (from, 2, Cents::from_dollars(150))
        );
        let listed: Vec<_> = history.iter().map(|a| a.id.0).collect();
        assert_eq!(listed, [3]);

        let (earlier, history) = split_history(
            vec![
                allocation(1, day(2026, 4, 30), 50),
                allocation(2, day(2026, 5, 1), 25),
            ],
            from,
        );
        assert!(earlier.is_none(), "a lone allocation was summed");
        assert_eq!(history.len(), 2);
    }

    /// A failure reading the plug's asks costs the annotation and nothing
    /// else: the transfers still resolve, and every figure in the waterfall
    /// below them is still right, exactly as `App::planning_view` keeps them
    /// on the screen. Propagated instead, it would replace the whole tab with
    /// one sentence over a gap the tab could simply omit.
    ///
    /// Reachable because `transfer::plan` reaches the strict target reader
    /// only through the plug, and skips a line at zero: a payday whose fixed
    /// bills took the whole excess has a plug of nothing, so `plan` returns
    /// `Ok` where the asks beside it do not.
    #[test]
    fn a_failure_reading_the_plugs_asks_costs_the_annotation_and_nothing_else() {
        let db = seeded();
        let account = account::list(&db).unwrap()[0].id;
        account::set_group(&db, account, account::Group::Checking).unwrap();
        crate::db::txn::insert(
            &db,
            &crate::db::txn::NewTxn {
                // $100 past the default target and buffer, so the excess
                // is a hundred dollars and the housing cap takes all of it.
                date: today(),
                cents: Cents::from_dollars(15_100),
                account_id: account,
                description: "opening".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
        // A housing bill far past that, so the cap leaves the plug nothing
        // and `Line::CurrentHousing` is the only line with anything in it.
        crate::db::bill::insert(
            &db,
            &crate::db::bill::NewBill {
                label: "Mortgage".to_string(),
                cents: Cents::from_dollars(10_000),
                category: crate::db::bill::Category::Housing,
                sort: 0,
            },
        )
        .unwrap();
        let container =
            account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 1, None).unwrap();
        crate::db::goal::insert(
            &db,
            &crate::db::goal::NewGoal {
                name: "Couch".to_string(),
                container_account_id: container,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: true,
                floating: false,
                note: None,
            },
        )
        .unwrap();

        let view = plan_view(&db, today(), today()).unwrap();

        assert_eq!(
            view.plan.lines.goals,
            Cents::ZERO,
            "the plug moved something"
        );
        // The transfers are unaffected: the housing line is real, resolves,
        // and is what the owner opens the tab to read.
        let transfers = view.transfers.as_ref().expect("the transfers failed");
        assert_eq!(transfers.len(), 1);
        // Only the gap those asks would have measured is missing, and an
        // ask of nothing draws no row.
        assert_eq!(view.spread_ask_total, Cents::ZERO);
        assert_eq!(view.goals_level, None, "a failed read passed for zero");
        assert_eq!(
            crate::transfer::unmet_asks(view.plan.lines.goals, view.spread_ask_total),
            None
        );
        // And the waterfall the failure says nothing about is intact.
        assert!(view.plan.shortfall.total() > Cents::ZERO);
        assert_eq!(view.housing.len(), 1);
    }

    /// The payday `Unmet Asks` exists for is the one where every line is
    /// zero, and that is the payday `transfer::plan` refuses outright -- so
    /// the asks the tab measures the plug against cannot be read through that
    /// call. Asserted on `plan_view` and not on a fixture: a `PlanView` built
    /// by hand carries whatever total it is given, and `html::planning` draws
    /// the row off that, so the production read is what this pins.
    #[test]
    fn a_payday_with_nothing_to_transfer_still_reports_what_its_goals_asked() {
        let db = seeded();
        let account = account::list(&db).unwrap()[0].id;
        account::set_group(&db, account, account::Group::Checking).unwrap();
        // An excess of nothing puts every line at zero -- what a payday whose
        // fixed bills took the whole of it produces, and what `plan` refuses.
        crate::db::setting::set(&db, crate::db::setting::key::PINNED_EXCESS, Cents::ZERO).unwrap();
        let container =
            account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 1, None).unwrap();
        crate::db::goal::insert(
            &db,
            &crate::db::goal::NewGoal {
                name: "Couch".to_string(),
                container_account_id: container,
                base_cents: Cents::from_dollars(1_000),
                // One pay period out, so it asks for the whole of what it
                // lacks rather than a fraction of it.
                goal_date: Some(today() + chrono::Duration::days(14)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();

        let view = plan_view(&db, today(), today()).unwrap();

        assert_eq!(
            view.plan.lines.goals,
            Cents::ZERO,
            "the plug moved something"
        );
        let Err(message) = &view.transfers else {
            panic!("a payday with every line at zero resolved to transfers");
        };
        assert_eq!(message, transfer::NOTHING_TO_TRANSFER);
        // And the asks are still read, so the tab still says the plug covers
        // none of them.
        assert_eq!(view.spread_ask_total, Cents::from_dollars(1_000));
        assert_eq!(
            transfer::unmet_asks(view.plan.lines.goals, view.spread_ask_total),
            Some(Cents::from_dollars(-1_000))
        );
    }

    /// A goal added once the pinned payday is written asks nothing of it, so
    /// the tab measures the plug against what the pin froze.
    #[test]
    fn a_goal_added_after_a_pinned_payday_is_written_does_not_move_the_tabs_asks() {
        let db = seeded();
        let checking = account::list(&db).unwrap()[0].id;
        account::set_group(&db, checking, account::Group::Checking).unwrap();
        let container =
            account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 1, None).unwrap();
        let add = |name: &str, dollars: i64| {
            crate::db::goal::insert(
                &db,
                &crate::db::goal::NewGoal {
                    name: name.to_string(),
                    container_account_id: container,
                    base_cents: Cents::from_dollars(dollars),
                    goal_date: Some(today() + chrono::Duration::days(14)),
                    recurring_goal_id: None,
                    interest_eligible: true,
                    sort: 0,
                    taxed: false,
                    floating: false,
                    note: None,
                },
            )
            .unwrap();
        };
        add("Couch", 1_000);
        plan::pin(&db, Cents::ZERO, today()).unwrap();
        add("Lamp", 300);

        let asked = || plan_view(&db, today(), today()).unwrap().spread_ask_total;
        assert_eq!(asked(), Cents::from_dollars(1_300));

        let paycheck = crate::db::goal::BatchKind::Paycheck;
        crate::db::goal::insert_batch(&db, paycheck, today()).unwrap();
        assert_eq!(asked(), Cents::from_dollars(1_000));

        plan::unpin(&db, today()).unwrap();
        assert_eq!(asked(), Cents::from_dollars(1_300));
    }

    /// The mask is process-global and still installed when `main` regains
    /// control, so a report written under it would be a page of scrambled
    /// figures over the one file that cannot be regenerated without quitting
    /// a normal session.
    #[test]
    fn a_demo_run_writes_nothing_and_leaves_an_existing_report_untouched() {
        let dir = scratch("demo");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, "the real figures").unwrap();

        let outcome = write_if_enabled(&seeded(), &configured(&dir), today(), true).unwrap();

        assert!(matches!(outcome, Outcome::Skipped));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the real figures");
    }

    /// The whole gate, over a real database rather than three arguments: a
    /// second quit finds the page it would have written already on the disk
    /// and leaves it exactly where it is, mtime included -- a rename is what
    /// a sync client uploads.
    #[test]
    fn a_second_quit_over_an_unchanged_database_leaves_the_page_untouched() {
        let dir = scratch("unchanged");
        let db_dir = scratch("unchanged-db");
        std::fs::create_dir_all(&db_dir).unwrap();
        let db_path = db_dir.join("money.db");
        // The real day, not this module's `today()`: what the gate compares
        // against is the day the file on the disk was written, and that is a
        // fact about the clock rather than about the financial date a run is
        // quoting. A directory with no page in it is due whatever day it is
        // told, so the first write does not care which one this is.
        {
            let db = crate::db::open(&db_path).unwrap();
            account::insert(&db, "CHK", "Everyday", account::Kind::Cash, 0, None).unwrap();
            write_if_enabled(&db, &configured(&dir), Local::now().date_naive(), false).unwrap();
        }
        let before = std::fs::metadata(dir.join(FILE_NAME))
            .unwrap()
            .modified()
            .unwrap();
        // Read back off the page rather than taken from the clock again: a run
        // that crossed local midnight between the write above and here would
        // otherwise be due, and this test would go red once a year.
        let day = DateTime::<Local>::from(before).date_naive();

        // A fresh connection over a database already at this version, with
        // nothing written through it -- the shape of a quit that changed
        // nothing.
        let db = crate::db::open(&db_path).unwrap();
        let outcome = write_if_enabled(&db, &configured(&dir), day, false).unwrap();

        assert!(matches!(outcome, Outcome::Unchanged), "{outcome:?}");
        let after = std::fs::metadata(dir.join(FILE_NAME))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(before, after, "the page was rewritten");
    }

    /// The bar's widths are strings in the payload, which is the one shape
    /// a minifier reaching into a `<script>` could rewrite -- and a blank
    /// track would draw as a portfolio holding none of anything.
    #[test]
    fn minification_leaves_the_allocation_bar_its_widths() {
        let dir = scratch("bar");
        let written = write(&with_holdings(), &dir, today()).unwrap();
        let page = std::fs::read_to_string(&written.path).unwrap();
        let payload = html::payload(&page);
        let funds = payload["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "funds")
            .unwrap();
        let bar = funds["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["t"] == "Bar")
            .expect("no bar");
        assert_eq!(
            bar["segments"][0],
            serde_json::json!(["75.00", 0]),
            "the U.S. stock segment lost its width: {bar}"
        );
    }

    /// A goal's history is read off the database with the rest of the page,
    /// and reaches the disk as an entry the goal's row points at by index --
    /// a row pointing at the wrong entry would open another goal's history.
    #[test]
    fn a_goals_history_reaches_the_disk_and_still_opens() {
        let db = seeded();
        let container =
            account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 1, None).unwrap();
        let couch = crate::db::goal::insert(
            &db,
            &crate::db::goal::NewGoal {
                name: "Couch".to_string(),
                container_account_id: container,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        for (date, cents, note) in [
            (
                today() - chrono::Duration::days(30),
                Cents(40_012),
                Some("Interest"),
            ),
            (today(), Cents::from_dollars(-100), None),
        ] {
            crate::db::goal::insert_allocation(&db, couch, date, cents, note, None).unwrap();
        }

        let snapshot = Snapshot::load(&db, today(), Local::now()).unwrap();
        let history = &snapshot.containers[0].rows[0].history;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].cents, Cents(40_012), "not oldest first");

        let dir = scratch("history");
        let written = write(&db, &dir, today()).unwrap();
        let payload = html::payload(&std::fs::read_to_string(&written.path).unwrap());
        let savings = &payload["tabs"][3];
        assert_eq!(savings["id"], "savings");
        let goal = &savings["blocks"][1]["rows"][1];
        assert_eq!(goal["c"][0], "Couch");
        let history = &payload["histories"][goal["h"].as_u64().unwrap() as usize];
        assert_eq!(history["name"], "Couch", "the name opens another history");
        let rows = history["rows"].to_string();
        assert!(
            rows.contains("400.12"),
            "the history lost its cents: {rows}"
        );
        assert!(
            rows.contains("300.12"),
            "the history lost its total: {rows}"
        );
    }

    /// A goal whose name spells the data block's closer, in a container of
    /// its own: what the payload must carry through the minifier as text.
    fn with_a_hostile_goal() -> Db {
        let db = seeded();
        let container =
            account::insert(&db, "SAV", "Rainy Day", account::Kind::Cash, 1, None).unwrap();
        crate::db::goal::insert(
            &db,
            &crate::db::goal::NewGoal {
                name: HOSTILE.to_string(),
                container_account_id: container,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        db
    }

    const HOSTILE: &str = "a</script><b>&\"";

    /// The minifier rewrites the whole file, and the page is nothing without
    /// two things in it: the data block, parsing back to the very view `html`
    /// built, and the script that draws it.
    #[test]
    fn minification_keeps_the_payload_and_the_renderer() {
        let db = with_a_hostile_goal();
        let dir = scratch("payload");
        let written = write(&db, &dir, today()).unwrap();
        let page = std::fs::read_to_string(&written.path).unwrap();

        assert!(is_the_page(&page), "the doctype did not survive");
        let snapshot = Snapshot::load(&db, today(), Local::now()).unwrap();
        let payload = html::payload(&page);
        assert_eq!(
            payload,
            serde_json::to_value(html::page_view(&snapshot)).unwrap()
        );
        assert_eq!(payload["histories"][0]["name"], HOSTILE);
        assert!(page.contains("JSON.parse("), "the renderer is gone");
        let unquoted = page.replace('"', "");
        for tab in html::TABS {
            assert!(
                unquoted.contains(&format!("id={}-panel", tab.id)),
                "no {} panel",
                tab.id
            );
        }
    }
}
