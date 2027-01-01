use super::SheetRange;
use crate::money::Cents;
use crate::rate::{BasisPoints, Percent};
use anyhow::{Result, bail};
use calamine::Data;
use chrono::NaiveDate;

/// One cell, with everything past the sheet's used range reading as blank.
///
/// `calamine` answers `None` off the end of the range, and every reader below
/// already turns `Data::Empty` into `None`, so the two absences are the same
/// absence to a caller. Collapsing them here is what lets a block scan run to
/// `range.height()` without checking whether each column reaches that far.
pub fn at(range: &SheetRange, row: usize, col: usize) -> Data {
    range.get((row, col)).cloned().unwrap_or(Data::Empty)
}

/// A cell as the workbook names it: row 24 and column 5 of `Planning` is
/// `Planning!F25`. Nothing is read past column `Z`, so one letter is enough.
pub fn name(sheet: &str, row: usize, col: usize) -> String {
    format!("{sheet}!{}{}", char::from(b'A' + col as u8), row + 1)
}

/// A monetary cell. Excel stores these as f64; every real amount in the
/// workbook is exact to the cent, so rounding at 2dp is lossless here.
pub fn as_cents(value: &Data) -> Option<Cents> {
    match value {
        Data::Float(f) => Some(Cents((f * 100.0).round() as i64)),
        Data::Int(i) => Some(Cents(i * 100)),
        _ => None,
    }
}

/// A percentage cell (`Constants!E2` = 0.0625) as basis points.
pub fn as_rate_bp(value: &Data) -> Option<BasisPoints> {
    match value {
        Data::Float(f) => Some(BasisPoints((f * 10_000.0).round() as i64)),
        Data::Int(i) => Some(BasisPoints(i * 10_000)),
        _ => None,
    }
}

/// A date cell's day.
///
/// A serial below 1 is read as naming none: zero is what a formula pointing at
/// an empty cell returns, and a fraction is a time alone. calamine spells
/// either as the day before 1900, or as the first of a workbook counting from
/// 1904, which no date here is early enough to be.
pub fn as_date(value: &Data) -> Option<NaiveDate> {
    match value {
        Data::DateTime(dt) if (0.0..1.0).contains(&dt.as_f64()) => None,
        // `ExcelDateTime::as_datetime` requires calamine's `chrono` feature,
        // which this crate does not enable. `to_ymd_hms_milli` has no such
        // gate, so it works with calamine's default features.
        Data::DateTime(dt) => {
            let (year, month, day, ..) = dt.to_ymd_hms_milli();
            NaiveDate::from_ymd_opt(year as i32, month as u32, day as u32)
        }
        Data::DateTimeIso(s) => {
            let prefix = s.get(..10)?;
            NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok()
        }
        _ => None,
    }
}

pub fn as_text(value: &Data) -> Option<String> {
    match value {
        Data::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => None,
    }
}

/// A ledger description: [`as_text`], or what a cell holding a number, a date
/// or a boolean reads as. A date is spelled as the app spells one, because
/// calamine prints its serial number.
///
/// Only a description is read this way. A name or an account code is matched
/// against others later, and a code stored as a number has already lost its
/// leading zeros; a description is prose, and the number is what was typed.
pub fn as_description(value: &Data) -> Option<String> {
    match value {
        Data::Int(_) | Data::Float(_) | Data::Bool(_) => Some(shown(value)),
        _ => as_text(value).or_else(|| as_date(value).map(|date| date.to_string())),
    }
}

/// A cell that may be blank but, filled, has to be the number `read` takes.
///
/// `read` alone answers `None` for a blank and for `"30%"` typed as text, and
/// a caller that skips on `None` would drop the second without a word. `name`
/// is the cell as the sheet names it, for the refusal.
pub fn number_or_blank<T>(
    value: &Data,
    name: &str,
    read: fn(&Data) -> Option<T>,
) -> Result<Option<T>> {
    filled_or_blank(value, name, "a number", read)
}

/// [`number_or_blank`] for a cell that has to be text: a name typed as a
/// number, or an error where one belongs, is not a cell left out.
pub fn text_or_blank(value: &Data, name: &str) -> Result<Option<String>> {
    filled_or_blank(value, name, "text", as_text)
}

/// [`number_or_blank`] for a cell that has to be a date. A date typed as text
/// is refused, and so is a bare serial number: calamine reads a date cell
/// whose number format has been lost as an ordinary number.
///
/// A date cell holding zero is a blank here and not in [`is_blank`], because
/// zero is a figure to the other readers.
pub fn date_or_blank(value: &Data, name: &str) -> Result<Option<NaiveDate>> {
    if is_blank_date(value) {
        return Ok(None);
    }
    filled_or_blank(value, name, "a date", as_date)
}

fn filled_or_blank<T>(
    value: &Data,
    name: &str,
    wanted: &str,
    read: fn(&Data) -> Option<T>,
) -> Result<Option<T>> {
    let found = read(value);
    if found.is_none() && !is_blank(value) {
        bail!("{name} is not {wanted}: {}", shown(value));
    }
    Ok(found)
}

/// Whether a cell holds nothing a reader of the sheet would see: a formula
/// returning `""` is as blank as a cell never typed in.
pub fn is_blank(value: &Data) -> bool {
    match value {
        Data::Empty => true,
        Data::String(_) => as_text(value).is_none(),
        _ => false,
    }
}

/// [`is_blank`] for a cell a date belongs in, where a date-formatted zero is
/// blank too: it is what a formula pointing at an empty cell returns.
pub fn is_blank_date(value: &Data) -> bool {
    is_blank(value) || matches!(value, Data::DateTime(dt) if dt.as_f64() == 0.0)
}

/// What a cell holds, for a message to quote. Text is in quotes, so `"30"`
/// does not read as the number it is refused for not being, and a date is
/// spelled out, because calamine prints its serial number. A serial that names
/// no day is printed with its format, which is all that is wrong with it.
pub fn shown(value: &Data) -> String {
    match value {
        Data::String(text) => format!("{text:?}"),
        Data::Bool(b) => b.to_string().to_uppercase(),
        _ => match as_date(value) {
            Some(date) => format!("the date {date}"),
            None if matches!(value, Data::DateTime(_)) => {
                format!("{value} formatted as a date or time")
            }
            None => value.to_string(),
        },
    }
}

/// A fraction cell expressed as whole percent: `0.35` becomes `35`.
///
/// Accepts `Int` as well as `Float`, because a cell edited to a whole number
/// round-trips as an integer and would otherwise be read as absent — which,
/// combined with a default, fails silently.
pub fn as_percent(value: &Data) -> Option<Percent> {
    match value {
        Data::Float(f) => Some(Percent((f * 100.0).round() as i64)),
        Data::Int(i) => Some(Percent(i * 100)),
        _ => None,
    }
}

pub fn as_i64(value: &Data) -> Option<i64> {
    match value {
        Data::Int(i) => Some(*i),
        Data::Float(f) if f.fract() == 0.0 => Some(*f as i64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::Cents;
    use calamine::{Cell, CellErrorType, Data, ExcelDateTime, ExcelDateTimeType, Range};
    use chrono::NaiveDate;

    #[test]
    fn a_cell_beyond_the_used_range_reads_as_blank() {
        // A range anchored at A1 holding one value at B2.
        let range: SheetRange = Range::from_sparse(vec![
            Cell::new((0, 0), Data::Empty),
            Cell::new((1, 1), Data::Float(2.5)),
        ])
        .unwrap();

        assert_eq!(at(&range, 1, 1), Data::Float(2.5));
        assert_eq!(at(&range, 0, 0), Data::Empty);
        assert_eq!(at(&range, 99, 99), Data::Empty);
    }

    #[test]
    fn floats_become_exact_cents() {
        // Individual workbook amounts are clean to the cent even though sums
        // carry float dust.
        assert_eq!(as_cents(&Data::Float(-4500.85)), Some(Cents(-450_085)));
        assert_eq!(as_cents(&Data::Float(5000.35)), Some(Cents(500_035)));
        assert_eq!(as_cents(&Data::Float(2.4)), Some(Cents(240)));
        assert_eq!(as_cents(&Data::Int(-140)), Some(Cents(-14_000)));
        assert_eq!(as_cents(&Data::Empty), None);
        assert_eq!(as_cents(&Data::String("n/a".into())), None);
    }

    #[test]
    fn percentages_survive_as_basis_points() {
        // Constants!E2 holds 0.0625 as a raw float.
        assert_eq!(as_rate_bp(&Data::Float(0.0625)), Some(BasisPoints(625)));
        assert_eq!(as_rate_bp(&Data::Float(0.0)), Some(BasisPoints::ZERO));
    }

    #[test]
    fn dates_come_back_as_naive_dates() {
        let dt = ExcelDateTime::new(46246.0, ExcelDateTimeType::DateTime, false);
        assert_eq!(
            as_date(&Data::DateTime(dt)),
            NaiveDate::from_ymd_opt(2026, 8, 12)
        );
        assert_eq!(as_date(&Data::Empty), None);
    }

    fn date_cell(serial: f64) -> Data {
        Data::DateTime(ExcelDateTime::new(
            serial,
            ExcelDateTimeType::DateTime,
            false,
        ))
    }

    /// A formula pointing at an empty cell returns zero, which the cell's date
    /// format turns into the day before 1900.
    #[test]
    fn a_date_cell_holding_zero_reads_as_blank() {
        assert_eq!(as_date(&date_cell(0.0)), None);
        assert_eq!(
            date_or_blank(&date_cell(0.0), "Constants!J2").unwrap(),
            None
        );
    }

    #[test]
    fn a_time_with_no_day_is_refused_where_a_date_belongs() {
        assert_eq!(as_date(&date_cell(0.5)), None);
        let err = date_or_blank(&date_cell(0.5), "Constants!J2").unwrap_err();
        assert_eq!(
            err.to_string(),
            "Constants!J2 is not a date: 0.5 formatted as a date or time"
        );
    }

    #[test]
    fn the_first_day_excel_can_name_is_still_a_date() {
        assert_eq!(
            date_or_blank(&date_cell(1.0), "Constants!J2").unwrap(),
            NaiveDate::from_ymd_opt(1900, 1, 1)
        );
    }

    /// Zero is a figure, so only a date reader takes it for a cell left out.
    #[test]
    fn a_zero_formatted_as_a_date_is_refused_where_a_number_belongs() {
        let err = number_or_blank(&date_cell(0.0), "Planning!D1", as_cents).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Planning!D1 is not a number: 0 formatted as a date or time"
        );
    }

    #[test]
    fn iso_datetime_strings_parse_their_date_prefix() {
        assert_eq!(
            as_date(&Data::DateTimeIso("2026-08-12T00:00:00".to_string())),
            NaiveDate::from_ymd_opt(2026, 8, 12)
        );
    }

    #[test]
    fn iso_datetime_strings_that_do_not_parse_return_none_not_a_panic() {
        // Garbage that is at least 10 bytes long: the slice succeeds but the
        // date parse fails. Must return None, not propagate a parse error.
        assert_eq!(as_date(&Data::DateTimeIso("not-a-date".to_string())), None);
    }

    #[test]
    fn iso_datetime_strings_shorter_than_ten_bytes_do_not_panic() {
        // A naive `&s[..10]` slice would panic here: the string is only 5
        // bytes long, so byte index 10 is out of bounds.
        assert_eq!(as_date(&Data::DateTimeIso("2026".to_string())), None);
    }

    #[test]
    fn iso_datetime_strings_do_not_panic_on_a_multi_byte_boundary() {
        // Nine ASCII digits then a two-byte 'é': byte index 10 lands on the
        // second byte of 'é', which is not a char boundary. A naive
        // `&s[..10]` slice panics here; `String::get` must return None
        // instead.
        let s = "123456789é-08-2026";
        assert!(!s.is_char_boundary(10), "test fixture must hit a boundary");
        assert_eq!(as_date(&Data::DateTimeIso(s.to_string())), None);
    }

    #[test]
    fn text_trims_and_rejects_blanks() {
        assert_eq!(
            as_text(&Data::String("  Transfer  ".into())),
            Some("Transfer".to_string())
        );
        assert_eq!(as_text(&Data::String("   ".into())), None);
        assert_eq!(as_text(&Data::Empty), None);
    }

    #[test]
    fn a_filled_cell_that_is_not_a_number_is_refused_showing_what_it_holds() {
        let date = ExcelDateTime::new(46246.0, ExcelDateTimeType::DateTime, false);
        for (value, shown) in [
            (Data::String("30".into()), "\"30\""),
            (Data::Error(CellErrorType::Div0), "#DIV/0!"),
            (Data::Bool(true), "TRUE"),
            (Data::DateTime(date), "the date 2026-08-12"),
        ] {
            let err = number_or_blank(&value, "Planning!D1", as_cents).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("Planning!D1 is not a number: {shown}")
            );
        }
    }

    #[test]
    fn a_number_is_read_and_a_blank_is_none_where_a_cell_may_be_either() {
        let read = |value| number_or_blank(&value, "Planning!F19", as_rate_bp).unwrap();

        assert_eq!(read(Data::Float(0.3)), Some(BasisPoints(3_000)));
        assert_eq!(read(Data::Int(0)), Some(BasisPoints::ZERO));
        assert_eq!(read(Data::Empty), None);
        assert_eq!(read(Data::String("".into())), None);
        assert_eq!(read(Data::String("  ".into())), None);
    }

    #[test]
    fn fractions_read_as_whole_percent_from_either_representation() {
        assert_eq!(as_percent(&Data::Float(0.35)), Some(Percent(35)));
        assert_eq!(as_percent(&Data::Float(0.5)), Some(Percent(50)));
        // A cell edited to a whole number arrives as an integer.
        assert_eq!(as_percent(&Data::Int(0)), Some(Percent::ZERO));
        assert_eq!(as_percent(&Data::Empty), None);
    }

    #[test]
    fn integers_read_from_either_representation() {
        assert_eq!(as_i64(&Data::Int(26)), Some(26));
        assert_eq!(as_i64(&Data::Float(26.0)), Some(26));
        assert_eq!(as_i64(&Data::Float(26.4)), None);
    }
}
