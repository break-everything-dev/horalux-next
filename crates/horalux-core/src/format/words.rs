//! The time in English words, for `%{words}`, `%{fuzzy}` and the word face.
//!
//! * [`time_in_words`]: how a time is read aloud from a digital clock, such
//!   as "ten twenty-three", "ten oh five", "ten o’clock", "noon".
//! * [`Phrase`]: how a person tells the time, rounded to a
//!   [`WordPrecision`]: "twenty-three minutes past ten", "twenty-five to
//!   eleven", "quarter past ten", "half past ten", "midnight".
//! * [`GRID`] and [`Phrase::grid_cells`]: a 12 × 10 letter grid (Horalux's own
//!   layout) in which the words of a five-minute phrase can be lit, plus 0..=4
//!   extra-minute dots for exact precision.
//!
//! Only English is provided; month and day names are localised elsewhere
//! (strftime), but the words are not.

use crate::config::WordPrecision;

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 6] = ["", "", "twenty", "thirty", "forty", "fifty"];

/// A number from 0 to 59 in words: `"seven"`, `"twenty-three"`, `"fifty"`.
/// Larger numbers are written with digits.
pub fn number(n: u32) -> String {
    match n {
        0..=19 => ONES[n as usize].to_owned(),
        20..=59 => {
            let (t, o) = ((n / 10) as usize, (n % 10) as usize);
            if o == 0 { TENS[t].to_owned() } else { format!("{}-{}", TENS[t], ONES[o]) }
        }
        _ => n.to_string(),
    }
}

/// The hour `h` (0..=23) on a twelve-hour dial in words: 0 and 12 are
/// `"twelve"`, 13 is `"one"`.
pub fn hour12(h: u32) -> &'static str {
    match h % 12 {
        0 => "twelve",
        n => ONES[n as usize],
    }
}

/// The time as read from a digital clock: `"ten twenty-three"`,
/// `"ten oh five"`, `"ten o’clock"`, `"noon"`, `"midnight"`.
pub fn time_in_words(h: u32, m: u32) -> String {
    let (h, m) = (h % 24, m % 60);
    match (h, m) {
        (0, 0) => "midnight".into(),
        (12, 0) => "noon".into(),
        (_, 0) => format!("{} o’clock", hour12(h)),
        (_, 1..=9) => format!("{} oh {}", hour12(h), number(m)),
        _ => format!("{} {}", hour12(h), number(m)),
    }
}

/// How the minutes relate to the hour in a [`Phrase`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Relation {
    /// On the hour ("ten o’clock", "noon").
    OnTheHour,
    /// Minutes past the hour.
    Past,
    /// Minutes to the next hour.
    To,
}

/// A spoken time, already rounded to its precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Phrase {
    /// Minutes before or after the hour, 0..=30 (0 when on the hour).
    pub minutes: u32,
    /// Past, to, or on the hour.
    pub relation: Relation,
    /// The hour the phrase refers to, 0..=23 (already advanced for "to").
    pub hour: u32,
    /// Minutes the phrase leaves out (0..=4), shown as dots on the word grid
    /// with [`WordPrecision::Exact`]. Always 0 for the other precisions.
    pub extra: u32,
}

impl Phrase {
    /// The phrase for `h:m` (24-hour) at `precision`, rounded to the nearest
    /// five or fifteen minutes (exact keeps every minute).
    pub fn new(h: u32, m: u32, precision: WordPrecision) -> Self {
        let step = match precision {
            WordPrecision::Exact => 1,
            WordPrecision::Five => 5,
            WordPrecision::Quarter => 15,
        };
        let total = (h % 24) * 60 + m % 60;
        let rounded = ((total + step / 2) / step * step) % (24 * 60);
        Self::from_minutes(rounded, 0)
    }

    /// The phrase for the word grid, which can only show five-minute words:
    /// exact precision rounds *down* to five minutes and keeps the rest in
    /// [`Phrase::extra`]; the other precisions round as [`Phrase::new`].
    pub fn for_grid(h: u32, m: u32, precision: WordPrecision) -> Self {
        match precision {
            WordPrecision::Exact => {
                let total = (h % 24) * 60 + m % 60;
                Self::from_minutes(total / 5 * 5, total % 5)
            }
            WordPrecision::Five | WordPrecision::Quarter => Self::new(h, m, precision),
        }
    }

    fn from_minutes(total: u32, extra: u32) -> Self {
        let (h, m) = (total / 60, total % 60);
        match m {
            0 => Self { minutes: 0, relation: Relation::OnTheHour, hour: h, extra },
            1..=30 => Self { minutes: m, relation: Relation::Past, hour: h, extra },
            _ => Self { minutes: 60 - m, relation: Relation::To, hour: (h + 1) % 24, extra },
        }
    }

    /// The minutes part: `"quarter"`, `"half"`, `"twenty-five"`,
    /// `"twenty-three minutes"`, `"one minute"`; empty on the hour.
    pub fn minutes_words(&self) -> String {
        match self.minutes {
            0 => String::new(),
            15 => "quarter".into(),
            30 => "half".into(),
            1 => "one minute".into(),
            m if m.is_multiple_of(5) => number(m),
            m => format!("{} minutes", number(m)),
        }
    }

    /// The hour part: `"ten"`, or `"noon"`/`"midnight"` on the hour at 12 and 0.
    pub fn hour_words(&self) -> &'static str {
        match (self.relation, self.hour) {
            (Relation::OnTheHour, 0) => "midnight",
            (Relation::OnTheHour, 12) => "noon",
            _ => hour12(self.hour),
        }
    }

    /// Whether the phrase ends in "o’clock" (on the hour, except noon and midnight).
    pub fn oclock(&self) -> bool {
        self.relation == Relation::OnTheHour && !self.hour.is_multiple_of(12)
    }

    /// The phrase as one line: `"twenty-five to eleven"`.
    pub fn sentence(&self) -> String {
        self.lines().join(" ")
    }

    /// The phrase broken into two balanced lines for display, such as
    /// `["twenty-five to", "eleven"]`, `["ten", "o’clock"]` or `["noon"]`.
    pub fn lines(&self) -> Vec<String> {
        match self.relation {
            Relation::OnTheHour if self.oclock() => vec![self.hour_words().into(), "o’clock".into()],
            Relation::OnTheHour => vec![self.hour_words().into()],
            Relation::Past => vec![format!("{} past", self.minutes_words()), self.hour_words().into()],
            Relation::To => vec![format!("{} to", self.minutes_words()), self.hour_words().into()],
        }
    }

    /// The lit cells of [`GRID`] as `(row, first column, length)` runs, in
    /// reading order. Exact minutes that are not a multiple of five are not
    /// representable on the grid and are ignored here (see [`Phrase::extra`]).
    pub fn grid_cells(&self) -> Vec<(usize, usize, usize)> {
        let mut cells = vec![IT, IS];
        let m = self.minutes - self.minutes % 5;
        match m {
            5 => cells.push(MIN_FIVE),
            10 => cells.push(MIN_TEN),
            15 => cells.push(QUARTER),
            20 => cells.push(TWENTY),
            25 => cells.extend([TWENTY, MIN_FIVE]),
            30 => cells.push(HALF),
            _ => {}
        }
        match self.relation {
            Relation::Past if m > 0 => cells.push(PAST),
            Relation::To if m > 0 => cells.push(TO),
            _ => {}
        }
        match (self.relation, self.hour) {
            (Relation::OnTheHour, 0) => cells.push(MIDNIGHT),
            (Relation::OnTheHour, 12) => cells.push(NOON),
            _ => cells.push(HOURS[(self.hour % 12) as usize]),
        }
        if self.oclock() {
            cells.push(OCLOCK);
        }
        cells
    }
}

/// The word grid: 10 rows of 12 letters. Unused cells hold filler letters
/// (including a hidden "HORA" and "LUX").
pub const GRID: [&str; 10] = [
    "ITNISETWENTY",
    "QUARTERDFIVE",
    "HALFTENUPAST",
    "TOJNOONXONEQ",
    "TWOTHREEFOUR",
    "FIVESIXSEVEN",
    "EIGHTNINETEN",
    "ELEVENTWELVE",
    "HORAMIDNIGHT",
    "LUXZKVOCLOCK",
];

/// Number of columns of [`GRID`].
pub const GRID_COLUMNS: usize = 12;

const IT: (usize, usize, usize) = (0, 0, 2);
const IS: (usize, usize, usize) = (0, 3, 2);
const TWENTY: (usize, usize, usize) = (0, 6, 6);
const QUARTER: (usize, usize, usize) = (1, 0, 7);
const MIN_FIVE: (usize, usize, usize) = (1, 8, 4);
const HALF: (usize, usize, usize) = (2, 0, 4);
const MIN_TEN: (usize, usize, usize) = (2, 4, 3);
const PAST: (usize, usize, usize) = (2, 8, 4);
const TO: (usize, usize, usize) = (3, 0, 2);
const NOON: (usize, usize, usize) = (3, 3, 4);
const MIDNIGHT: (usize, usize, usize) = (8, 4, 8);
const OCLOCK: (usize, usize, usize) = (9, 6, 6);
/// Hour words indexed by `hour % 12` (0 = twelve).
const HOURS: [(usize, usize, usize); 12] = [
    (7, 6, 6), // twelve
    (3, 8, 3), // one
    (4, 0, 3), // two
    (4, 3, 5), // three
    (4, 8, 4), // four
    (5, 0, 4), // five
    (5, 4, 3), // six
    (5, 7, 5), // seven
    (6, 0, 5), // eight
    (6, 5, 4), // nine
    (6, 9, 3), // ten
    (7, 0, 6), // eleven
];

#[cfg(test)]
mod tests {
    use super::*;

    fn grid_text(p: &Phrase) -> String {
        p.grid_cells().iter().map(|&(r, c, n)| GRID[r][c..c + n].to_owned()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn numbers() {
        assert_eq!(number(0), "zero");
        assert_eq!(number(7), "seven");
        assert_eq!(number(20), "twenty");
        assert_eq!(number(23), "twenty-three");
        assert_eq!(number(59), "fifty-nine");
        assert_eq!(number(61), "61");
    }

    #[test]
    fn read_aloud() {
        assert_eq!(time_in_words(10, 23), "ten twenty-three");
        assert_eq!(time_in_words(22, 5), "ten oh five");
        assert_eq!(time_in_words(10, 0), "ten o’clock");
        assert_eq!(time_in_words(0, 0), "midnight");
        assert_eq!(time_in_words(12, 0), "noon");
        assert_eq!(time_in_words(0, 30), "twelve thirty");
        assert_eq!(time_in_words(12, 45), "twelve forty-five");
    }

    #[test]
    fn exact_phrases() {
        let s = |h, m| Phrase::new(h, m, WordPrecision::Exact).sentence();
        assert_eq!(s(10, 23), "twenty-three minutes past ten");
        assert_eq!(s(10, 1), "one minute past ten");
        assert_eq!(s(10, 59), "one minute to eleven");
        assert_eq!(s(10, 15), "quarter past ten");
        assert_eq!(s(10, 30), "half past ten");
        assert_eq!(s(10, 31), "twenty-nine minutes to eleven");
        assert_eq!(s(10, 45), "quarter to eleven");
        assert_eq!(s(10, 50), "ten to eleven");
        assert_eq!(s(10, 0), "ten o’clock");
        assert_eq!(s(0, 0), "midnight");
        assert_eq!(s(12, 0), "noon");
        assert_eq!(s(23, 45), "quarter to twelve");
        assert_eq!(s(0, 10), "ten past twelve");
    }

    #[test]
    fn rounded_phrases() {
        let five = |h, m| Phrase::new(h, m, WordPrecision::Five).sentence();
        assert_eq!(five(10, 23), "twenty-five past ten");
        assert_eq!(five(10, 22), "twenty past ten");
        assert_eq!(five(10, 37), "twenty-five to eleven");
        assert_eq!(five(10, 58), "eleven o’clock");
        assert_eq!(five(23, 58), "midnight");
        assert_eq!(five(11, 58), "noon");
        assert_eq!(five(11, 57), "five to twelve");
        assert_eq!(five(10, 2), "ten o’clock");
        let quarter = |h, m| Phrase::new(h, m, WordPrecision::Quarter).sentence();
        assert_eq!(quarter(10, 23), "half past ten");
        assert_eq!(quarter(10, 22), "quarter past ten");
        assert_eq!(quarter(10, 53), "eleven o’clock");
        assert_eq!(quarter(10, 52), "quarter to eleven");
        assert_eq!(quarter(10, 40), "quarter to eleven");
    }

    #[test]
    fn lines_are_balanced() {
        assert_eq!(Phrase::new(10, 35, WordPrecision::Five).lines(), ["twenty-five to", "eleven"]);
        assert_eq!(Phrase::new(10, 0, WordPrecision::Five).lines(), ["ten", "o’clock"]);
        assert_eq!(Phrase::new(0, 0, WordPrecision::Five).lines(), ["midnight"]);
    }

    #[test]
    fn grid_spells_every_five_minutes() {
        for &row in &GRID {
            assert_eq!(row.len(), GRID_COLUMNS, "{row}");
        }
        let g = |h, m| grid_text(&Phrase::for_grid(h, m, WordPrecision::Five));
        assert_eq!(g(10, 25), "IT IS TWENTY FIVE PAST TEN");
        assert_eq!(g(10, 35), "IT IS TWENTY FIVE TO ELEVEN");
        assert_eq!(g(10, 0), "IT IS TEN OCLOCK");
        assert_eq!(g(12, 0), "IT IS NOON");
        assert_eq!(g(0, 0), "IT IS MIDNIGHT");
        assert_eq!(g(9, 45), "IT IS QUARTER TO TEN");
        assert_eq!(g(9, 30), "IT IS HALF PAST NINE");
        assert_eq!(g(11, 50), "IT IS TEN TO TWELVE");
        // Every phrase of the day is spelled in reading order without overlaps.
        for h in 0..24 {
            for m in 0..60 {
                let cells = Phrase::for_grid(h, m, WordPrecision::Exact).grid_cells();
                let flat: Vec<(usize, usize)> =
                    cells.iter().flat_map(|&(r, c, n)| (c..c + n).map(move |c| (r, c))).collect();
                assert!(flat.windows(2).all(|w| w[0] < w[1]), "{h}:{m} {cells:?}");
            }
        }
    }

    #[test]
    fn grid_exact_keeps_extra_minutes() {
        let p = Phrase::for_grid(10, 23, WordPrecision::Exact);
        assert_eq!((p.minutes, p.extra), (20, 3));
        assert_eq!(grid_text(&p), "IT IS TWENTY PAST TEN");
        let p = Phrase::for_grid(10, 58, WordPrecision::Exact);
        assert_eq!((p.minutes, p.relation, p.extra), (5, Relation::To, 3));
    }
}
