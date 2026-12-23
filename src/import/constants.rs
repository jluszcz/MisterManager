use super::cell::{self, as_date, as_i64, as_rate_bp, as_text};
use super::{SheetRange, Sheets, sheet};
use crate::db::Db;
use crate::db::account::{self, Kind};
use crate::db::setting::{self, key};
use crate::rate::BasisPoints;
use anyhow::{Context, Result, ensure};

/// Sheet `Constants` layout:
///
/// ```text
///   A            C              E               G                    H                  J      K
/// 1 Cash Accounts Credit Accounts Sales Tax Rate Annual Pay Periods  Pay Period Length  Today  Birth Date
/// 2 CHK          CC1            0.0625          26                  14                 ...    ...
/// 3 SAV          CC2
/// 4 BKR          CHK
/// 5              CC3
/// ```
///
/// One code can appear in both columns -- a checking account and a card at
/// the same bank -- which is why accounts are keyed by `(code, kind)`.
pub fn import(db: &Db, sheets: &mut Sheets) -> Result<()> {
    import_range(db, &sheet(sheets, "Constants")?)
}

fn import_range(db: &Db, range: &SheetRange) -> Result<()> {
    let at = |row: usize, col: usize| cell::at(range, row, col);

    // The sheet stores codes in its own column order and nothing else, so a
    // new account is named by its code, takes its kind's default band, and
    // appends to whatever that kind already holds. All three are the owner's
    // to change on the Accounts screen, and `account` is not an imported
    // table, so a change made there survives a `--replace`.
    for (column, kind) in [(0usize, Kind::Cash), (2usize, Kind::Credit)] {
        let mut sort = account::list_by_kind(db, kind)?.len() as i64;
        for row in 1..range.height() {
            let Some(code) = as_text(&at(row, column)) else {
                continue;
            };
            if account::by_code(db, &code, kind)?.is_some() {
                continue;
            }
            account::insert(db, &code, &code, kind, sort, None)?;
            sort += 1;
        }
    }

    let rate_bp = as_rate_bp(&at(1, 4)).context("Constants!E2 is not a sales tax rate")?;
    // `calc::tax` takes the rate as it is given, so one below zero would put
    // every taxed goal's target under its own base, and a percentage typed as a
    // whole number would multiply it.
    ensure!(
        (BasisPoints::ZERO..BasisPoints::ONE).contains(&rate_bp),
        "Constants!E2 is a sales tax rate of {}%, which is not at least 0% and \
         below 100%: the cell holds a fraction, so 7% is 0.07 and not 7",
        rate_bp.exact_percent()
    );
    setting::set(db, key::TAX_RATE, rate_bp)?;

    let periods = as_i64(&at(1, 6)).context("Constants!G2 is not an integer")?;
    crate::plan::check_periods_per_year(periods).context("Constants!G2")?;
    setting::set(db, key::PAY_PERIODS_PER_YEAR, periods)?;

    if let Some(today) = as_date(&at(1, 9)) {
        setting::set(db, key::WORKBOOK_TODAY, today)?;
    }
    if let Some(birth) = as_date(&at(1, 10)) {
        setting::set(db, key::BIRTH_DATE, birth)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use calamine::{Data, Range};

    /// A `Constants` sheet holding the two cells the import requires.
    fn constants_sheet(rate: Data, periods: i64) -> SheetRange {
        let mut range = Range::new((0, 0), (1, 10));
        range.set_value((1, 4), rate); // E2
        range.set_value((1, 6), Data::Int(periods)); // G2
        range
    }

    /// Every taxed goal's target is its base with this rate on it, so a
    /// negative one would call a goal met short of its own price.
    #[test]
    fn a_negative_sales_tax_rate_in_the_sheet_is_refused_naming_its_cell() {
        let db = db::open_in_memory().unwrap();

        let Err(err) = import_range(&db, &constants_sheet(Data::Float(-0.1025), 26)) else {
            panic!("a negative sales tax rate was imported");
        };

        let err = format!("{err:#}");
        assert!(err.contains("Constants!E2"), "{err}");
        assert!(err.contains("-10.25%"), "{err}");
        assert_eq!(setting::get(&db, key::TAX_RATE).unwrap(), None);
    }

    #[test]
    fn a_sales_tax_rate_of_zero_in_the_sheet_is_imported() {
        let db = db::open_in_memory().unwrap();

        import_range(&db, &constants_sheet(Data::Int(0), 26)).unwrap();

        assert_eq!(
            setting::get(&db, key::TAX_RATE).unwrap(),
            Some(BasisPoints::ZERO)
        );
    }

    /// `1` and `7` are how 1% and 7% look typed as whole numbers, which is
    /// what the error has to say back.
    #[test]
    fn a_sales_tax_rate_of_a_hundred_percent_or_more_in_the_sheet_is_refused_naming_its_cell() {
        for (rate, figure) in [
            (Data::Int(1), "100%"),
            (Data::Int(7), "700%"),
            (Data::Float(10.25), "1025%"),
        ] {
            let db = db::open_in_memory().unwrap();

            let Err(err) = import_range(&db, &constants_sheet(rate, 26)) else {
                panic!("a sales tax rate of {figure} was imported");
            };

            let err = format!("{err:#}");
            assert!(err.contains("Constants!E2"), "{err}");
            assert!(err.contains(figure), "{err}");
            assert!(err.contains("7% is 0.07"), "{err}");
            assert_eq!(setting::get(&db, key::TAX_RATE).unwrap(), None);
        }
    }

    #[test]
    fn a_sales_tax_rate_just_under_a_hundred_percent_in_the_sheet_is_imported() {
        let db = db::open_in_memory().unwrap();

        import_range(&db, &constants_sheet(Data::Float(0.9999), 26)).unwrap();

        assert_eq!(
            setting::get(&db, key::TAX_RATE).unwrap(),
            Some(BasisPoints(9_999))
        );
    }

    /// `calc` clamps such a count to one period a year, which would spend a
    /// whole year of every bill out of each paycheck.
    #[test]
    fn a_pay_period_count_below_one_in_the_sheet_is_refused_naming_its_cell() {
        for periods in [-26, 0] {
            let db = db::open_in_memory().unwrap();
            let range = constants_sheet(Data::Float(0.0625), periods);

            let Err(err) = import_range(&db, &range) else {
                panic!("{periods} pay periods a year were imported");
            };

            let err = format!("{err:#}");
            assert!(err.contains("Constants!G2"), "{err}");
            assert!(err.contains(&periods.to_string()), "{err}");
        }
    }
}
