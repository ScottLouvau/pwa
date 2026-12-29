//! Write results as Markdown tables with fixed column widths, so they line up in the console too.

use num_format::{Locale, ToFormattedString};
use crate::word::Word;

/// Align the first column left if it has text, and every other column right.
pub fn write(headers: &[&str], rows: &[Vec<String>], text_first: bool) -> String {
    let widths: Vec<usize> = headers.iter().enumerate().map(|(i, header)| {
        rows.iter().map(|row| row[i].chars().count()).chain([header.chars().count(), 3]).max().unwrap()
    }).collect();

    let left = |i: usize| i == 0 && text_first;
    let line = |cells: &mut dyn Iterator<Item = &str>| {
        let mut line = String::from("|");
        for (i, cell) in cells.enumerate() {
            let width = widths[i];
            line += &if left(i) { format!(" {cell:<width$} |") } else { format!(" {cell:>width$} |") };
        }

        line + "\n"
    };

    let mut result = line(&mut headers.iter().copied());
    let rules: Vec<String> = widths.iter().enumerate().map(|(i, width)| {
        if left(i) { "-".repeat(*width) } else { "-".repeat(width - 1) + ":" }
    }).collect();
    result += &line(&mut rules.iter().map(|s| s.as_str()));

    for row in rows {
        result += &line(&mut row.iter().map(|s| s.as_str()));
    }

    result
}

/// Write openings with their results, best first. Improve reads this back with --finalists.
pub fn openings<'a>(rows: impl Iterator<Item = (&'a [Word], f64, usize, usize)>, answers: usize) -> String {
    let mut title = GUESSES;
    let rows: Vec<Vec<String>> = rows.map(|(guesses, turns, letters, clusters)| {
        if guesses.len() == 2 { title = GUESS_PAIR; }

        let mut row = vec![words(guesses)];
        row.extend(scores(turns, answers, letters, clusters));
        row
    }).collect();

    write(&[title, "Turns", "Turn Avg", "Letters", "Clusters"], &rows, true)
}

const GUESS_PAIR: &str = "Guess Pair";
const GUESSES: &str = "Guesses";

/// Read the guesses from one line of 'openings'. Return None for the header.
pub fn parse_opening(line: &str) -> Option<&str> {
    let cell = line.trim().trim_start_matches('|').split('|').next()?.trim();
    let header = cell == GUESS_PAIR || cell == GUESSES || cell.chars().all(|c| c == '-' || c == ':');
    if header { None } else { Some(cell) }
}

/// Write the Turns, Turn Avg, Letters and Clusters columns.
pub fn scores(turns: f64, answers: usize, letters: usize, clusters: usize) -> [String; 4] {
    [tenths(turns), format!("{:.3}", turns / answers as f64), count(letters), count(clusters)]
}

pub fn words(words: &[Word]) -> String {
    words.iter().map(|w| w.to_string().to_ascii_uppercase()).collect::<Vec<_>>().join(" ")
}

pub fn count(value: usize) -> String {
    value.to_formatted_string(&Locale::en)
}

/// Write a positive value with commas and one decimal place.
pub fn tenths(value: f64) -> String {
    let tenths = (value * 10.0).round() as usize;
    format!("{}.{}", count(tenths / 10), tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wv;

    #[test]
    fn openings_table() {
        let (first, second) = (wv("slant, price"), wv("clint, parse"));
        let table = openings([(&first[..], 8364.96, 7240, 1066), (&second[..], 98.04, 12, 7)].into_iter(), 2315);
        assert_eq!(table, "\
| Guess Pair  |   Turns | Turn Avg | Letters | Clusters |
| ----------- | ------: | -------: | ------: | -------: |
| SLANT PRICE | 8,365.0 |    3.613 |   7,240 |    1,066 |
| CLINT PARSE |    98.0 |    0.042 |      12 |        7 |
");

        // Read the guesses back, skipping both header lines.
        assert_eq!(table.lines().filter_map(parse_opening).collect::<Vec<_>>(), vec!["SLANT PRICE", "CLINT PARSE"]);
    }
}
