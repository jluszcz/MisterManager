use super::cell::{self, as_cents, as_date, as_text};
use super::{CellData, SheetRange, Workbook, sheet};
use crate::db::account::{self, Kind};
use crate::db::txn::{self, NewTxn};
use crate::db::{AccountId, Db};

use anyhow::{Context, Result};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Imported {
    pub cash_rows: usize,
    pub credit_rows: usize,
    /// Rows that could not be read, described well enough to find in the sheet.
    pub skipped: Vec<String>,
    /// Rows that were imported with an empty description, because the cell
    /// holding theirs could not be read. Kept apart from `skipped`, since the
    /// amount of each is in its account's balance.
    pub undescribed: Vec<String>,
}

pub fn import(db: &Db, sheets: &mut impl Workbook) -> Result<Imported> {
    let mut report = Imported::default();
    let mut import_sheet = |name, kind| {
        let range = sheet(sheets, name)?;
        import_range(db, &range, name, kind, &mut report)
    };
    let cash_rows = import_sheet("Cash", Kind::Cash)?;
    let credit_rows = import_sheet("Credit", Kind::Credit)?;
    Ok(Imported {
        cash_rows,
        credit_rows,
        ..report
    })
}

/// `A=Date, B=Amount, C=Acct, D=Description`, header in row 1.
fn import_range(
    db: &Db,
    range: &SheetRange,
    name: &str,
    kind: Kind,
    report: &mut Imported,
) -> Result<usize> {
    let mut ids: HashMap<String, AccountId> = HashMap::new();
    let mut count = 0;

    for row in 1..range.height() {
        let get = |col: usize| cell::at(range, row, col);
        // Excel line number, for messages the reader can act on.
        let line = row + 1;

        let Some(date) = as_date(&get(0)) else {
            // Trailing blank rows inside the table range are normal, but a
            // row carrying an amount, an account, or a description is a
            // real row with a bad date and must be reported rather than
            // dropped.
            if has_data_despite_bad_date(&get(1), &get(2), &get(3)) {
                report
                    .skipped
                    .push(format!("{name}!A{line}: unreadable date"));
            }
            continue;
        };
        let Some(cents) = as_cents(&get(1)) else {
            report
                .skipped
                .push(format!("{name}!B{line}: unreadable amount"));
            continue;
        };
        let Some(code) = as_text(&get(2)) else {
            let code = get(2);
            report.skipped.push(if cell::is_blank(&code) {
                format!("{name}!C{line}: missing account")
            } else {
                format!(
                    "{name}!C{line}: account code is not text: {}",
                    cell::shown(&code)
                )
            });
            continue;
        };
        let description = get(3);
        let readable = cell::as_description(&description);
        if readable.is_none() && !cell::is_blank_date(&description) {
            report.undescribed.push(format!(
                "{}: {}",
                cell::name(name, row, 3),
                cell::shown(&description)
            ));
        }

        let account_id = match ids.get(&code) {
            Some(id) => *id,
            None => {
                let account = account::by_code(db, &code, kind)?.with_context(|| {
                    format!("{name}!C{line}: no {kind:?} account with code {code:?}")
                })?;
                ids.insert(code.clone(), account.id);
                account.id
            }
        };

        txn::insert(
            db,
            &NewTxn {
                date,
                cents,
                account_id,
                description: readable.unwrap_or_default(),
                recurring_txn_id: None,
            },
        )?;
        count += 1;
    }
    Ok(count)
}

/// Whether a row whose date failed to parse is nonetheless real: it carries
/// an amount, an account code, or a description, readable or not. A genuinely
/// blank trailing row inside the table range carries none of the three, and is
/// not reported.
fn has_data_despite_bad_date(amount: &CellData, code: &CellData, description: &CellData) -> bool {
    [amount, code, description]
        .iter()
        .any(|c| !cell::is_blank(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::Cents;
    use crate::test_support::day;
    use calamine::{CellErrorType, ExcelDateTime, ExcelDateTimeType, Range};

    fn text(s: &str) -> CellData {
        CellData::String(s.into())
    }

    fn date(serial: f64) -> CellData {
        CellData::DateTime(ExcelDateTime::new(
            serial,
            ExcelDateTimeType::DateTime,
            false,
        ))
    }

    /// A `Cash` sheet of `rows` under its header, imported beside one `CHK`
    /// account: the transactions written, and the import's report.
    fn import_sheet(rows: &[[CellData; 4]]) -> (Vec<txn::Txn>, Imported) {
        let db = crate::db::open_in_memory().unwrap();
        account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut sheet = Range::new((0, 0), (rows.len() as u32, 3));
        for (row, cells) in (1..).zip(rows) {
            for (col, value) in (0..).zip(cells) {
                sheet.set_value((row, col), value.clone());
            }
        }

        let mut report = Imported::default();
        let count = import_range(&db, &sheet, "Cash", Kind::Cash, &mut report).unwrap();

        let every_day = txn::Filter {
            kind: Kind::Cash,
            account_id: None,
            from: day(1800, 1, 1),
            to: day(2100, 1, 1),
        };
        let txns = txn::list(&db, &every_day).unwrap();
        assert_eq!(txns.len(), count);
        (txns, report)
    }

    /// What each transaction of [`import_sheet`] is dated and moves, and what
    /// is skipped.
    fn import_rows(rows: &[[CellData; 4]]) -> (Vec<(chrono::NaiveDate, Cents)>, Vec<String>) {
        let (txns, report) = import_sheet(rows);
        let txns = txns.into_iter().map(|t| (t.date, t.cents)).collect();
        (txns, report.skipped)
    }

    /// The description one row holding `cell` in `D` is imported with, and
    /// what is reported of it. The row has to come in whatever the cell holds.
    fn import_description(cell: CellData) -> (String, Vec<String>) {
        let (txns, report) = import_sheet(&[[date(46246.0), CellData::Int(50), text("CHK"), cell]]);
        assert_eq!(report.skipped, [""; 0]);
        let [txn] = txns.as_slice() else {
            panic!("one row went in and {} came out", txns.len());
        };
        assert_eq!(
            (txn.date, txn.cents),
            (day(2026, 8, 12), Cents::from_dollars(50))
        );
        (txn.description.clone(), report.undescribed)
    }

    #[test]
    fn a_description_that_is_a_number_a_date_or_a_boolean_is_imported_as_its_text() {
        for (cell, expected) in [
            (CellData::Float(2027.0), "2027"),
            (CellData::Int(2027), "2027"),
            (CellData::Float(12.5), "12.5"),
            (CellData::Float(0.0), "0"),
            (date(46246.0), "2026-08-12"),
            (
                CellData::DateTimeIso("2026-08-12T00:00:00".into()),
                "2026-08-12",
            ),
            (CellData::Bool(true), "TRUE"),
        ] {
            assert_eq!(import_description(cell), (expected.to_string(), vec![]));
        }
    }

    #[test]
    fn a_description_that_cannot_be_read_is_reported_and_its_row_still_imports() {
        for (cell, shown) in [
            (CellData::Error(CellErrorType::Ref), "#REF!"),
            (date(0.5), "0.5 formatted as a date or time"),
        ] {
            assert_eq!(
                import_description(cell),
                (String::new(), vec![format!("Cash!D2: {shown}")])
            );
        }
    }

    #[test]
    fn a_text_description_is_trimmed_and_a_blank_one_is_empty_with_nothing_reported() {
        for (cell, expected) in [
            (text("Coffee"), "Coffee"),
            (text("  Coffee "), "Coffee"),
            (text("2027.0"), "2027.0"),
            (CellData::Empty, ""),
            (text(""), ""),
            (text("  "), ""),
            (date(0.0), ""),
        ] {
            assert_eq!(import_description(cell), (expected.to_string(), vec![]));
        }
    }

    /// The row is not imported, so saying it came in without a description
    /// would be false.
    #[test]
    fn a_skipped_row_with_an_unreadable_description_is_reported_only_as_skipped() {
        let (txns, report) = import_sheet(&[[
            date(46246.0),
            CellData::Int(50),
            CellData::Empty,
            CellData::Error(CellErrorType::Ref),
        ]]);

        assert!(txns.is_empty(), "{txns:?}");
        assert_eq!(report.skipped, ["Cash!C2: missing account"]);
        assert_eq!(report.undescribed, [""; 0]);
    }

    #[test]
    fn a_ledger_row_dated_zero_is_skipped_as_having_an_unreadable_date() {
        let (txns, skipped) = import_rows(&[
            [date(0.0), CellData::Int(50), text("CHK"), text("Coffee")],
            [date(46246.0), CellData::Int(75), text("CHK"), text("Lunch")],
        ]);

        assert_eq!(txns, [(day(2026, 8, 12), Cents::from_dollars(75))]);
        assert_eq!(skipped, ["Cash!A2: unreadable date"]);
    }

    #[test]
    fn a_ledger_row_with_an_unreadable_amount_is_skipped_naming_its_cell() {
        for amount in [
            text("$100"),
            CellData::Error(CellErrorType::Ref),
            CellData::Empty,
        ] {
            let (txns, skipped) = import_rows(&[
                [date(46246.0), amount.clone(), text("CHK"), text("Coffee")],
                [date(46246.0), CellData::Int(75), text("CHK"), text("Lunch")],
            ]);

            assert_eq!(
                txns,
                [(day(2026, 8, 12), Cents::from_dollars(75))],
                "{amount:?}"
            );
            assert_eq!(skipped, ["Cash!B2: unreadable amount"], "{amount:?}");
        }
    }

    #[test]
    fn a_ledger_row_holding_nothing_but_a_zero_date_is_not_reported() {
        let blank = CellData::Empty;
        let (txns, skipped) = import_rows(&[[date(0.0), blank.clone(), blank.clone(), blank]]);

        assert_eq!(txns, []);
        assert!(skipped.is_empty(), "{skipped:?}");
    }

    #[test]
    fn an_account_code_that_is_not_text_is_skipped_showing_what_it_holds() {
        for (code, shown) in [
            (CellData::Float(7.0), "7"),
            (CellData::Error(CellErrorType::Ref), "#REF!"),
        ] {
            let (txns, skipped) =
                import_rows(&[[date(46246.0), CellData::Int(50), code, text("Coffee")]]);

            assert_eq!(txns, []);
            assert_eq!(
                skipped,
                [format!("Cash!C2: account code is not text: {shown}")]
            );
        }
    }

    #[test]
    fn a_blank_account_code_is_skipped_as_missing() {
        for blank in [CellData::Empty, text(""), text("  ")] {
            let (txns, skipped) =
                import_rows(&[[date(46246.0), CellData::Int(50), blank, text("Coffee")]]);

            assert_eq!(txns, []);
            assert_eq!(skipped, ["Cash!C2: missing account"]);
        }
    }

    #[test]
    fn a_bad_date_row_with_only_an_account_code_is_reported() {
        assert!(has_data_despite_bad_date(
            &CellData::Empty,
            &CellData::String("CHK".to_string()),
            &CellData::Empty,
        ));
    }

    #[test]
    fn a_genuinely_empty_row_is_not_reported() {
        assert!(!has_data_despite_bad_date(
            &CellData::Empty,
            &CellData::Empty,
            &CellData::Empty,
        ));
    }

    #[test]
    fn a_bad_date_row_is_reported_when_all_it_holds_is_a_cell_that_cannot_be_read() {
        let text_amount = CellData::String("$100".to_string());
        let error = CellData::Error(CellErrorType::Ref);
        let blank = CellData::Empty;
        for [amount, code, description] in [
            [&text_amount, &blank, &blank],
            [&error, &blank, &blank],
            [&blank, &CellData::Float(7.0), &blank],
            [&blank, &blank, &error],
        ] {
            assert!(
                has_data_despite_bad_date(amount, code, description),
                "{amount:?}, {code:?}, {description:?}"
            );
        }
    }

    #[test]
    fn a_row_of_empty_and_whitespace_strings_is_not_reported() {
        for blank in ["", "  "].map(|s| CellData::String(s.to_string())) {
            assert!(!has_data_despite_bad_date(&blank, &blank, &blank));
        }
    }
}
