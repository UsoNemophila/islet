//! The month grid beside the Expanded clock: weeks start on Sunday, and
//! the month is placed from today's date and weekday alone.

/// Days in `month` (1..=12) of `year`; 31 for an out-of-range month.
pub fn days_in_month(year: u16, month: u16) -> u16 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// A month laid out in Sunday-first weeks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Month {
    /// The column of the 1st (0 = Sunday).
    pub first_col: u8,
    pub days: u8,
    /// How many weeks the month spans (4..=6).
    pub rows: u8,
}

/// This month, from today's date and weekday (`wDayOfWeek`, 0 = Sunday).
pub fn month_of(year: u16, month: u16, day: u16, weekday: u16) -> Month {
    let days = days_in_month(year, month) as u8;
    let back = ((day.max(1) - 1) % 7) as u8;
    let first_col = ((weekday % 7) as u8 + 7 - back) % 7;
    Month { first_col, days, rows: (first_col + days).div_ceil(7) }
}

/// The (row, column) of `day` (1-based) in the month's grid.
pub fn cell(m: Month, day: u8) -> (u8, u8) {
    let i = m.first_col + day.max(1) - 1;
    (i / 7, i % 7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_lengths_with_leap_years() {
        assert_eq!(days_in_month(2026, 1), 31);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(2026, 4), 30);
        assert_eq!(days_in_month(2026, 11), 30);
        assert_eq!(days_in_month(2026, 12), 31);
    }

    #[test]
    fn first_day_from_todays_weekday() {
        // 2026-11-28 is a Saturday (6): 11/1 is a Sunday.
        assert_eq!(month_of(2026, 11, 28, 6), Month { first_col: 0, days: 30, rows: 5 });
        // 2026-08-01 is a Saturday with 31 days: 6 rows.
        assert_eq!(month_of(2026, 8, 15, 6), Month { first_col: 6, days: 31, rows: 6 });
        // 2026-02-01 is a Sunday, 28 days: 4 rows.
        assert_eq!(month_of(2026, 2, 10, 2), Month { first_col: 0, days: 28, rows: 4 });
        // Today is the 1st.
        assert_eq!(month_of(2026, 12, 1, 2).first_col, 2);
    }

    #[test]
    fn cells_run_left_to_right_then_down() {
        let m = month_of(2026, 11, 28, 6);
        assert_eq!(cell(m, 1), (0, 0));
        assert_eq!(cell(m, 7), (0, 6));
        assert_eq!(cell(m, 8), (1, 0));
        assert_eq!(cell(m, 28), (3, 6));
        assert_eq!(cell(m, 30), (4, 1));
        let aug = month_of(2026, 8, 15, 6);
        assert_eq!(cell(aug, 31), (5, 1));
    }
}
