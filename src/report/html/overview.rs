//! The Overview tab: the three projection columns, banded.

use crate::overview::{Balances, Overview, Section};
use crate::palette::Sense;
use crate::report::view::{Accounts, Block, Cell, Row, TabView, money as money_cell};

/// A balance row's three money cells, to the cent.
fn money_cells(b: Balances) -> Vec<Cell> {
    [b.to_date, b.adhoc, b.month_end]
        .into_iter()
        .map(|c| money_cell(Sense::Natural, c.to_string(), c))
        .collect()
}

fn view_row(first: Cell, balances: Balances, total: bool) -> Row {
    let mut c = vec![first];
    c.extend(money_cells(balances));
    Row {
        c,
        k: total.then(|| "tot".to_string()),
        h: None,
        d: None,
        m: None,
    }
}

/// The Overview as one table, the three dates its header row.
///
/// One table and not three, because a header only labels the rows under it
/// and a column only lines up with the column above it. The sections keep
/// their separation instead as `sep` on each one's first row, which is where
/// the script rules a line. Each date sits under what it is, on a line of its
/// own: the screen's header has no room for the words and this one does.
pub(super) fn view(o: &Overview, acc: &mut Accounts) -> TabView {
    let d = o.dates;
    let head = std::iter::once(String::new())
        .chain(
            [
                ("Today", d.to_date),
                ("Paycheck Eve", d.adhoc),
                ("Month-End", d.month_end),
            ]
            .map(|(name, date)| format!("{name}\n{}", date.format("%Y-%m-%d"))),
        )
        .collect();
    let mut rows = Vec::new();
    let mut push_section = |section: &Section, rows: &mut Vec<Row>| {
        let start = rows.len();
        for band in &section.bands {
            for line in &band.lines {
                let label = match &line.account {
                    Some(a) => acc.cell(a),
                    None => Cell::Text(line.label.clone()),
                };
                rows.push(view_row(label, line.balances, false));
            }
            if section.breaks_down() {
                let label = Cell::Text(band.group.label().to_string());
                rows.push(view_row(label, band.total, true));
            }
        }
        let label = Cell::Text(section.kind.label().to_string());
        rows.push(view_row(label, section.total, true));
        mark_separated(&mut rows[start]);
    };
    push_section(&o.cash, &mut rows);
    push_section(&o.credit, &mut rows);
    let start = rows.len();
    rows.push(view_row(Cell::Text("Net".to_string()), o.net, true));
    mark_separated(&mut rows[start]);
    TabView {
        id: "overview",
        blocks: vec![Block::Table {
            class: "ov",
            head,
            rows,
        }],
    }
}

fn mark_separated(row: &mut Row) {
    row.k = Some(match row.k.take() {
        Some(k) => format!("sep {k}"),
        None => "sep".to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{json, snapshot};
    use super::view;
    use crate::report::view::Accounts;
    use serde_json::json;

    fn table(snapshot: &crate::report::Snapshot) -> serde_json::Value {
        json(&view(&snapshot.overview, &mut Accounts::new()))["blocks"][0].clone()
    }

    #[test]
    fn the_three_projection_dates_head_the_overview() {
        let t = table(&snapshot(vec![], 1_000));
        assert_eq!(t["t"], "Table");
        assert_eq!(t["class"], "ov");
        assert_eq!(
            t["head"],
            json!([
                "",
                "Today\n2026-08-21",
                "Paycheck Eve\n2026-08-27",
                "Month-End\n2026-09-01"
            ])
        );
    }

    #[test]
    fn credit_totals_are_bold_and_net_closes_the_table() {
        let t = table(&snapshot(vec![], 1_000));
        let rows = t["rows"].as_array().unwrap();
        let label = |r: &serde_json::Value| r["c"][0].clone();
        // Cash: one account line, then its total; Credit likewise; then Net.
        assert_eq!(rows.len(), 5);
        assert_eq!(label(&rows[1]), "Cash");
        assert_eq!(rows[1]["k"], "tot");
        assert_eq!(label(&rows[3]), "Credit");
        assert_eq!(rows[3]["k"], "tot");
        let net = rows.last().unwrap();
        assert_eq!(label(net), "Net");
        assert_eq!(net["k"], "sep tot");
        assert_eq!(net["c"][1], "1,000.00");
    }

    #[test]
    fn each_sections_first_row_is_set_apart_and_a_single_band_has_no_subtotal() {
        let t = table(&snapshot(vec![], 1_000));
        let rows = t["rows"].as_array().unwrap();
        assert_eq!(rows[0]["k"], "sep");
        assert_eq!(rows[2]["k"], "sep");
        assert!(rows[0]["c"][0].is_number(), "an account is an index");
    }

    #[test]
    fn a_section_in_two_bands_subtotals_each_and_only_its_first_row_is_set_apart() {
        use crate::db::account::{Group, Kind};
        use crate::overview::{Balances, Band, Line};
        let b = |d| Balances {
            to_date: crate::money::Cents::from_dollars(d),
            adhoc: crate::money::Cents::from_dollars(d),
            month_end: crate::money::Cents::from_dollars(d),
        };
        let line = |label: &str, d| Line {
            account: None,
            label: label.to_string(),
            balances: b(d),
        };
        let mut s = snapshot(vec![], 0);
        s.overview.cash.bands = vec![
            Band {
                group: Group::Checking,
                lines: vec![line("Everyday", 100), line("Brokerage", 50)],
                total: b(150),
            },
            Band {
                group: Group::Savings,
                lines: vec![line("Rainy Day", 400)],
                total: b(400),
            },
        ];
        s.overview.cash.total = b(550);
        assert_eq!(s.overview.cash.kind, Kind::Cash);
        let t = table(&s);
        let rows = t["rows"].as_array().unwrap();
        let labels: Vec<_> = rows.iter().map(|r| r["c"][0].clone()).collect();
        assert_eq!(
            labels[..6],
            [
                json!("Everyday"),
                json!("Brokerage"),
                json!(Group::Checking.label()),
                json!("Rainy Day"),
                json!(Group::Savings.label()),
                json!("Cash"),
            ]
        );
        for i in [2, 4, 5] {
            assert_eq!(rows[i]["k"], "tot", "row {i}");
        }
        assert_eq!(rows[2]["c"][1], "150.00");
        let separated: Vec<_> = (0..rows.len())
            .filter(|&i| rows[i]["k"].as_str().is_some_and(|k| k.contains("sep")))
            .collect();
        // Cash's first row, Credit's first row, and Net.
        assert_eq!(separated, [0, 6, rows.len() - 1]);
    }

    #[test]
    fn a_negative_cash_balance_is_toned() {
        let t = table(&snapshot(vec![], -1_000));
        assert_eq!(t["rows"][0]["c"][1], json!(["-1,000.00", "neg"]));
    }
}
