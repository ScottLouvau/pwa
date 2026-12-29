// Store one line per completed work unit, in completion order.
// Header: version, scoring mode and a fingerprint of the search inputs.
// Record: unit ID, number scored, zero or more (turns, letters, guesses) groups and a checksum.

use super::{Opening, Options, Results, Score, Scoring, Word};
use std::{fs::{File, OpenOptions}, hash::{DefaultHasher, Hash, Hasher}, io::{self, BufRead, BufReader, Seek, SeekFrom, Write}, path::Path};

fn fingerprint(input: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    input.hash(&mut hash);
    hash.finish()
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid search checkpoint record")
}

/// The version covers changes to scoring and work partitioning. Thread count
/// deliberately isn't part of the identity. A newline commits one complete unit.
pub(super) fn open(path: &Path, answers: &[Word], valid: &[Word], initial: &[Word], count: usize,
    options: &Options, done: &mut [bool], results: &mut Results) -> io::Result<File> {
    // Check both word lists. Changing the order of valid guesses can change which guesses belong to each unit.
    let mut signature = fingerprint((answers, valid, initial, count, options.after,
        options.cutoff.to_bits(), options.ratio.to_bits(), done.len()));
    if options.scoring == Scoring::RandomNormal { signature = fingerprint((signature, options.normal)); }
    if options.budget.is_some() { signature = fingerprint((signature, options.budget, options.keep)); }

    let header = format!("wordle-search-v2 {:?} {signature:016x}\n", options.scoring);

    // Only one search may append to this file. Keep the lock until the search finishes.
    let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    file.try_lock()?;

    if file.metadata()?.len() == 0 {
        file.write_all(header.as_bytes())?;
        return Ok(file);
    }

    // Check the header before trusting any scores or modifying the file.
    let mut reader = BufReader::new(&file);
    let mut line = String::new();
    reader.read_line(&mut line)?;

    if line != header {
        return Err(io::Error::other("Checkpoint doesn't match this search. Check the word lists, scoring mode, guesses and filters."));
    }

    // Track the end of the last complete line in case the search stopped during a write.
    let mut offset = header.len() as u64;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 { break; }

        if !line.ends_with('\n') {
            file.set_len(offset)?;
            break;
        }

        offset += line.len() as u64;

        // A complete line with a bad checksum indicates damage. Do not silently drop it.
        let (record, check) = line.trim_end().rsplit_once(' ').ok_or_else(invalid)?;
        if u64::from_str_radix(check, 16).ok() != Some(fingerprint(record)) { return Err(invalid()); }

        // A unit may finish out of order, but should never appear twice.
        let mut fields = record.split_whitespace();
        let id: usize = fields.next().and_then(|s| s.parse().ok()).ok_or_else(invalid)?;
        if id >= done.len() || done[id] { return Err(invalid()); }

        done[id] = true;
        results.ranked += fields.next().and_then(|s| s.parse::<usize>().ok()).ok_or_else(invalid)?;

        // Rebuild the overall top N from the scores saved for each unit.
        while let Some(value) = fields.next() {
            let turns: f64 = value.parse().map_err(|_| invalid())?;
            let letters_found = fields.next().and_then(|s| s.parse().ok()).ok_or_else(invalid)?;
            let guesses = (0..initial.len() + count).map(|_| fields.next().and_then(Word::new).ok_or_else(invalid))
                .collect::<io::Result<Vec<_>>>()?;

            results.add(Opening { guesses, score: Score { turns, letters_found } });
        }
    }

    // Continue appending after the last recovered unit.
    file.seek(SeekFrom::End(0))?;
    Ok(file)
}

pub(super) fn append(file: &mut File, id: usize, results: &Results) -> io::Result<()> {
    // Write the full scores so a resumed search compares close results in the same order.
    let mut record = format!("{id} {}", results.ranked);
    for opening in &results.best {
        record += &format!(" {} {}", opening.score.turns, opening.score.letters_found);

        for word in &opening.guesses {
            record.push(' ');
            record += &word.to_string();
        }
    }

    // Build the entire line before writing it. The final newline marks a completed unit.
    let check = fingerprint(&record);
    record += &format!(" {check:016x}\n");
    file.write_all(record.as_bytes())
}
