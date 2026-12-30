//! The Funds tab: what the portfolio holds by asset class, against what the
//! age rule says it should.
//!
//! A spelling of the Funds screen rather than a reading of its own. The rows,
//! the four-class split and the apportioning behind them are
//! [`crate::allocation`]'s, the same list the screen draws; what is decided
//! here is only what this medium has to decide -- a bar of colors where the
//! screen spends glyphs, the swatch on each summary row that keys it,
//! and the accounts stacked and folded shut rather than cycled, a page having
//! no `Tab` to offer.
//!
//! **The bar is widths, settled here.** A charting library is the one thing
//! on a page read offline that could fail to arrive, so every segment's share
//! is computed now and the script only sets it, and the summary above the bar
//! writes every share out, so the bar is a picture of something the reader can
//! also read.

use crate::allocation::{self, Class};
use crate::db::fund_mix::Slice;
use crate::money::Cents;
use crate::palette::Sense;
use crate::rate::BasisPoints;
use crate::report::view::{Accounts, Block, Cell, Row, TabView, money, whole};
use crate::report::{Allocation, Holding};
use jluszcz_finance_utils::money::dollar_sign;

/// The summary's own header, in the Funds screen's column order and wording
/// -- and three of its seven columns short. The screen's tax columns
/// (`Taxable`, `Tax-deferred`, `Tax-free`) are a second question about the
/// same portfolio, where it is held rather than what it holds, and seven
/// columns do not fit a phone; the question the page is opened to answer is
/// the allocation against the age rule, which is these four.
const SUMMARY_HEADER: [&str; 4] = ["Class", "Target", "Actual", "\u{394}"];

/// The holdings' header, in the Funds screen's own wording.
///
/// `Account` is the heading above the table, so no column is spent on it.
/// `Mix` and `Stock%` are one quantity drawn twice -- a bar and the figure
/// beside it, both of them *one fund's* stock share -- and neither is here:
/// that share is `tui::app::funds::stock_share`'s two-class sum, private to
/// the module that feeds the screen, and spelling it again on this page would
/// be a second reading of what counts as stock.
///
/// **So a fund's own composition is not on this page anywhere.** The bar one
/// block up is a different quantity at a different granularity -- the whole
/// account apportioned across four classes -- and it cannot say which of the
/// rows below it is the bond fund. That is what the tab costs a reader on a
/// phone, and it is the price of not having two answers on record to one
/// question about one fund.
const HOLDINGS_HEADER: [&str; 2] = ["Ticker", "Balance"];

/// Nothing entered: no investment account holds a holding.
///
/// Named apart from [`NO_COMPOSITION`], because telling the two nothings
/// apart is the whole of what the sentences do -- a test standing in one
/// branch says which by the constant it reads rather than by restating prose
/// it would then drift from.
const NO_HOLDINGS: &str = "No holdings are on record, so there is nothing to look through yet.";

/// Holdings, but no filing behind a single one of them: the state every
/// database is in until something populates `fund_mix`.
const NO_COMPOSITION: &str =
    "No fund composition has been fetched, so there is nothing to look through yet.";

fn plain_row(c: Vec<Cell>) -> Row {
    Row {
        c,
        k: None,
        h: None,
        d: None,
        m: None,
    }
}

/// A share, or the `--` this page draws an absence with.
///
/// **Never a zero.** A bond target with no birth date behind it is a
/// question rather than a share of nothing, and a cell reading `0.00%` would
/// answer it -- wrongly, and with a figure the Δ beside it would then measure
/// the whole portfolio against. The mark is the Savings tab's, because the
/// page has one: a second spelling of "nothing here" would be a difference a
/// reader had to work out the meaning of.
fn percent_cell(share: Option<BasisPoints>) -> Cell {
    Cell::Text(match share {
        Some(share) => format!("{share}%"),
        None => "--".to_string(),
    })
}

/// The same cell, `neg` where the portfolio is short of what the rule asks.
///
/// A gap is the only thing in this table a reader has to act on, and
/// `palette::NEGATIVE` is what the page already spells every other shortfall
/// with. `SummaryRow::delta` is `actual - target`, so short is the negative
/// one; the screen's own `delta` closure makes the identical test, which is
/// what keeps the two mediums from coloring opposite halves of one column.
fn delta_cell(share: Option<BasisPoints>) -> Cell {
    match share {
        Some(share) if share.0 < 0 => Cell::Toned(format!("{share}%"), "neg".to_string()),
        other => percent_cell(other),
    }
}

/// Class, Target, Actual, Δ. The untargeted rows carry no target and so no
/// gap: the age rule has nothing to say about cash or about money a filing
/// could not place.
///
/// Each row carries its class's color as `c{n}`, drawn as a swatch beside the
/// label: these rows are the only key the bar below them has. The label itself
/// stays in the page's ink, where the Funds screen tints it.
fn summary_block(rows: &[allocation::SummaryRow]) -> Block {
    Block::Table {
        class: "fs",
        head: SUMMARY_HEADER.map(str::to_string).to_vec(),
        rows: rows
            .iter()
            .map(|row| Row {
                k: Some(format!("c{}", row.class.index())),
                ..plain_row(vec![
                    Cell::Text(row.class.label().to_string()),
                    percent_cell(row.target),
                    percent_cell(Some(row.actual)),
                    delta_cell(row.delta),
                ])
            })
            .collect(),
    }
}

/// The whole of a look-through as one bar, keyed by the summary above it.
///
/// **This is the one thing in the summary that splits the bonds**, for the
/// reason the screen's is: the age rule produces a single bond number, so the
/// row beside it cannot say whether the share is domestic or foreign. What
/// the four leave over is drawn as the track the segments sit on rather than
/// as a fifth segment, so the bar cannot read as though these four were the
/// whole portfolio.
///
/// A segment is a width and its class's place in `Class::ALL`, which is the
/// order [`crate::palette::CLASSES`] is written in -- nothing stores that
/// position, so the two move together. Segments are cut at the *cumulative*
/// share and differenced, exactly as `tui::fund::summary_bar` cuts its
/// glyphs: a filing that over-foots leaves a negative residual and puts the
/// four classes past 100% between them, and a segment that ran backwards
/// would draw over the one before it. The summary quotes each class's own
/// share rather than the clamped segment, since a figure is what a reader
/// checks the picture against.
fn bar_block(slices: &[Slice]) -> Block {
    let mut segments = Vec::new();
    let (mut cumulative, mut drawn) = (0i64, 0i64);
    for class in Class::ALL {
        cumulative += class.actual(slices).0;
        let end = cumulative.clamp(0, BasisPoints::ONE.0).max(drawn);
        segments.push((BasisPoints(end - drawn).to_string(), class.index()));
        drawn = end;
    }
    Block::Bar { segments }
}

/// What the summary covers, when it does not cover everything:
/// [`crate::allocation::Allocation::coverage`]'s own wording, which is what
/// the screen puts in the panel's title.
fn coverage_note(lookthrough: &crate::allocation::Allocation, blocks: &mut Vec<Block>) {
    if let Some(coverage) = lookthrough.coverage() {
        blocks.push(Block::Note {
            text: coverage.to_string(),
        });
    }
}

/// One account's holdings: the ticker and the balance the owner typed.
fn holdings_block(rows: &[Holding]) -> Block {
    Block::Table {
        class: "fh",
        head: HOLDINGS_HEADER.map(str::to_string).to_vec(),
        rows: rows
            .iter()
            .map(|row| plain_row(vec![Cell::Text(row.ticker.clone()), whole(row.balance)]))
            .collect(),
    }
}

/// How old the compositions are, once for the whole tab: the *oldest* filing
/// date, as `tui::fund::Funds::as_of` stamps the screen, because every share
/// above is only as current as its stalest input. Nothing where no holding
/// has a filing.
fn as_of_foot(allocation: &Allocation, blocks: &mut Vec<Block>) {
    let oldest = allocation
        .accounts
        .iter()
        .flat_map(|a| &a.holdings)
        .filter_map(|h| h.as_of)
        .min();
    if let Some(date) = oldest {
        blocks.push(Block::Foot {
            text: format!("Fund holdings as of {date}"),
        });
    }
}

/// What these holdings come to. Every one counts, priced or not: a balance is
/// known whether or not the fund's composition is, so this can be more than
/// the summary beside it covers, which is what the coverage note says. The
/// `$` is because a heading has no column of figures to say what it is.
///
/// The cents are dropped once, off the exact sum, as the Funds screen's title
/// drops them. Each row below drops its own, so the rows can add up to a few
/// dollars less than this.
fn total<'a>(holdings: impl IntoIterator<Item = &'a Holding>) -> Cell {
    let cents: Cents = holdings.into_iter().map(|h| h.balance).sum();
    let truncated = cents.trunc_to_dollar();
    let text = dollar_sign(&truncated.to_whole_dollars());
    money(Sense::Natural, text, truncated)
}

/// The portfolio, then one fold per investment account.
///
/// Each account carries both halves, because `Tab` on the screen narrows both
/// together; its summary is absent where it has no composition at all, a
/// table of dashes over every class saying only that a key has not been
/// pressed yet. Each empty state says which one it is in a sentence: an empty
/// panel would be a tab a reader taps and gets a blank page from, with no way
/// to tell a page with nothing to say from one that failed to build.
pub(super) fn view(allocation: &Allocation, acc: &mut Accounts) -> TabView {
    let mut blocks = Vec::new();
    if allocation.accounts.is_empty() {
        blocks.push(Block::Note {
            text: NO_HOLDINGS.to_string(),
        });
    } else {
        blocks.push(Block::Heading {
            text: Cell::Text("Allocation".to_string()),
            value: Some(total(allocation.accounts.iter().flat_map(|a| &a.holdings))),
        });
        if allocation.summary.is_empty() {
            blocks.push(Block::Note {
                text: NO_COMPOSITION.to_string(),
            });
        } else {
            coverage_note(&allocation.lookthrough, &mut blocks);
            blocks.push(summary_block(&allocation.summary));
            blocks.push(bar_block(&allocation.lookthrough.slices));
        }
        for a in &allocation.accounts {
            let mut inside = Vec::new();
            if !a.summary.is_empty() {
                coverage_note(&a.lookthrough, &mut inside);
                inside.push(summary_block(&a.summary));
                inside.push(bar_block(&a.lookthrough.slices));
            }
            inside.push(holdings_block(&a.holdings));
            blocks.push(Block::Fold {
                text: acc.cell(&a.account),
                value: total(&a.holdings),
                blocks: inside,
            });
        }
        as_of_foot(allocation, &mut blocks);
    }
    TabView {
        id: "funds",
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{json, snapshot};
    use super::{NO_COMPOSITION, NO_HOLDINGS, view};
    use crate::allocation::{self, Class};
    use crate::report::view::Accounts;
    use serde_json::json;

    fn blocks(a: &crate::report::Allocation) -> Vec<serde_json::Value> {
        json(&view(a, &mut Accounts::new()))["blocks"]
            .as_array()
            .unwrap()
            .clone()
    }

    #[test]
    fn no_holdings_says_so() {
        let mut a = snapshot(vec![], 1_000).allocation;
        a.accounts.clear();
        a.summary.clear();
        assert_eq!(blocks(&a), vec![json!({"t": "Note", "text": NO_HOLDINGS})]);
    }

    #[test]
    fn no_composition_says_so() {
        let mut a = snapshot(vec![], 1_000).allocation;
        a.summary.clear();
        a.lookthrough = allocation::Allocation::default();
        let drawn = blocks(&a);
        assert_eq!(drawn[0]["value"], "$11,000", "the total needs no filing");
        assert_eq!(drawn[1], json!({"t": "Note", "text": NO_COMPOSITION}));
        assert_eq!(drawn[2]["t"], "Fold", "the accounts still list");
    }

    #[test]
    fn the_portfolio_is_a_heading_a_summary_a_bar_then_a_fold_per_account() {
        let a = snapshot(vec![], 1_000).allocation;
        let drawn = blocks(&a);
        assert_eq!(
            drawn[0],
            json!({"t": "Heading", "text": "Allocation", "value": "$11,000"})
        );
        let at = |i: usize| drawn[i]["t"].as_str().unwrap().to_string();
        let from = if drawn[1]["t"] == "Note" { 2 } else { 1 };
        assert_eq!((at(from), at(from + 1)), ("Table".into(), "Bar".into()));
        assert_eq!(drawn[from]["class"], "fs");
        assert_eq!(
            drawn[from]["head"],
            json!(["Class", "Target", "Actual", "\u{394}"])
        );
        let folds = &drawn[from + 2..drawn.len() - 1];
        assert_eq!(folds.len(), a.accounts.len());
        for fold in folds {
            assert_eq!(fold["t"], "Fold", "an account drawn outside its fold");
            let inside = fold["blocks"].as_array().unwrap();
            assert!(inside.iter().any(|b| b["class"] == "fs"), "{fold}");
            assert!(inside.iter().any(|b| b["t"] == "Bar"), "{fold}");
            let fh = inside.last().unwrap();
            assert_eq!(fh["class"], "fh");
            assert_eq!(fh["head"], json!(["Ticker", "Balance"]));
        }
    }

    /// The first account's $9,000 includes the fund with no filing, which its
    /// summary leaves out.
    #[test]
    fn a_folded_account_still_states_what_it_holds() {
        let drawn = blocks(&snapshot(vec![], 1_000).allocation);
        let values: Vec<_> = drawn
            .iter()
            .filter(|b| b["t"] == "Fold")
            .map(|b| b["value"].clone())
            .collect();
        assert_eq!(values, vec![json!("$9,000"), json!("$2,000")]);
    }

    #[test]
    fn the_tab_ends_on_the_oldest_filing_date() {
        let drawn = blocks(&snapshot(vec![], 1_000).allocation);
        assert_eq!(
            drawn.last().unwrap(),
            &json!({"t": "Foot", "text": "Fund holdings as of 2026-03-31"})
        );
    }

    #[test]
    fn holdings_with_no_filing_among_them_state_no_date() {
        let mut a = snapshot(vec![], 1_000).allocation;
        for h in a.accounts.iter_mut().flat_map(|a| &mut a.holdings) {
            h.as_of = None;
        }
        let drawn = blocks(&a);
        assert_eq!(drawn.last().unwrap()["t"], "Fold", "{drawn:?}");
    }

    #[test]
    fn a_short_class_delta_is_negative() {
        let a = snapshot(vec![], 1_000).allocation;
        let drawn = blocks(&a);
        let rows = drawn.iter().find(|b| b["class"] == "fs").unwrap()["rows"].to_string();
        assert!(rows.contains(",\"neg\"]"), "no toned delta: {rows}");
    }

    #[test]
    fn the_bar_segments_never_exceed_the_whole() {
        let a = snapshot(vec![], 1_000).allocation;
        for block in blocks(&a).iter().filter(|b| b["t"] == "Bar") {
            let total: f64 = block["segments"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s[0].as_str().unwrap().parse::<f64>().unwrap())
                .sum();
            assert!(total <= 100.0 + 1e-9, "{total}");
            assert_eq!(
                block["segments"].as_array().unwrap().len(),
                Class::ALL.len()
            );
        }
    }

    /// The summary's rows are the bar's only key, so each has to name the
    /// color its class is drawn in.
    #[test]
    fn a_summary_row_carries_the_color_of_its_segment() {
        let drawn = blocks(&snapshot(vec![], 1_000).allocation);
        let fs = drawn.iter().find(|b| b["class"] == "fs").unwrap();
        let bar = drawn.iter().find(|b| b["t"] == "Bar").unwrap();
        for (i, class) in Class::ALL.iter().enumerate() {
            let row = &fs["rows"][i];
            assert_eq!(row["c"][0], class.label());
            assert_eq!(row["k"], format!("c{}", bar["segments"][i][1]));
        }
    }

    #[test]
    fn coverage_is_a_note() {
        let a = snapshot(vec![], 1_000).allocation;
        let drawn = blocks(&a);
        assert!(
            drawn.iter().any(
                |b| b["t"] == "Note" && b["text"].as_str().unwrap().contains("3 of 4 holdings")
            ),
            "{drawn:?}"
        );
    }

    /// A filing that over-foots puts the four classes past the whole between
    /// them: the residual is stated as the negative share it is, and the bar
    /// clamps at the whole rather than drawing a segment past it or one
    /// running backwards over the one before.
    #[test]
    fn a_mix_that_over_foots_states_a_negative_residual_and_draws_no_backwards_segment() {
        use crate::allocation::{Held, SummaryRow};
        use crate::db::account::TaxTreatment;
        use crate::db::fund_mix::{AssetClass, Slice};
        use crate::money::Cents;
        use crate::rate::BasisPoints;
        let mut a = snapshot(vec![], 1_000).allocation;
        let claimed = vec![Slice {
            class: AssetClass::UsStock,
            weight: BasisPoints(10_100),
        }];
        a.lookthrough = allocation::apportion(&[Held {
            balance: Cents::from_dollars(1_000),
            treatment: Some(TaxTreatment::Taxable),
            tax_free: BasisPoints::ZERO,
            mix: Some(claimed.as_slice()),
        }]);
        a.summary = Class::ALL
            .iter()
            .map(|class| {
                SummaryRow::new(
                    *class,
                    &a.lookthrough.slices,
                    super::super::fixture::targets(),
                )
            })
            .collect();
        let drawn = blocks(&a);
        let fs = drawn.iter().find(|b| b["class"] == "fs").unwrap();
        let other = fs["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["c"][0] == Class::Other.label())
            .expect("the excess has no row to land in");
        assert_eq!(other["c"][2], "-1.00%", "{other}");
        let bar = drawn.iter().find(|b| b["t"] == "Bar").unwrap();
        let widths: Vec<f64> = bar["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s[0].as_str().unwrap().parse().unwrap())
            .collect();
        assert!(widths.iter().all(|w| *w >= 0.0), "{widths:?}");
        assert_eq!(widths[0], 100.0, "{widths:?}");
        assert_eq!(widths.iter().sum::<f64>(), 100.0, "{widths:?}");
        assert_eq!(fs["rows"][0]["c"][2], "101.00%");
    }

    /// No birth date means no bond target: the row states neither a target
    /// nor a gap rather than measuring the portfolio against a zero.
    #[test]
    fn a_bond_target_with_no_birth_date_states_no_figure_in_either_of_its_cells() {
        use crate::rate::BasisPoints;
        let a = super::super::fixture::funds(crate::calc::fund::targets(None, BasisPoints(4_000)));
        let actual = Class::Bonds.actual(&a.lookthrough.slices);
        let drawn = blocks(&a);
        let fs = drawn.iter().find(|b| b["class"] == "fs").unwrap();
        let bonds = fs["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["c"][0] == Class::Bonds.label())
            .unwrap();
        assert_eq!(
            bonds["c"],
            json!(["Bonds", "--", format!("{actual}%"), "--"])
        );
    }
}
