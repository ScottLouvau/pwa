//! Find two word openings to play with a limited number of exceptions.
//! Estimate every opening quickly, then choose exceptions for the best ones.

use super::{checkpoint, run_units, Opening, Options, Results, Scoring, Word};
use crate::{response::{self, Response}, scrappy::budget};
use std::{collections::HashSet, io, sync::atomic::{AtomicUsize, Ordering::Relaxed}, thread};

const FIRST_WORDS: usize = 1000;   // First words to pair with every second word.
const SECOND_WORDS: usize = 3;     // Second words to consider for each first word.

pub(super) fn find_best(answers: &Vec<Word>, valid: &Vec<Word>, initial: &Vec<Word>, count: usize, words: &Vec<Word>,
    budget: usize, options: &Options) -> io::Result<Vec<Opening>> {
    if initial.len() + count != 2 || options.scoring == Scoring::Predicted || options.keep == 0
        || options.after.is_some() || options.cutoff > 0.0 || options.ratio > 0.0 {
        return Err(io::Error::other("With a budget, expected two total guesses, random guessing, and no cluster filters."));
    }

    // Estimates are repeatable, so the openings are always in the same order for the checkpoint.
    let mut openings = Screen::new(answers, valid, words, options.threads).openings(initial, budget, options.threads);
    openings.truncate(options.keep);

    let mut results = Results::default();
    let mut done = vec![false; openings.len()];
    let file = match options.checkpoint {
        Some(path) => Some(checkpoint::open(path, answers, valid, initial, count, options, &mut done, &mut results)?),
        None => None,
    };

    let pending: Vec<usize> = (0..openings.len()).filter(|i| !done[*i]).collect();
    let threads = options.threads.min(pending.len());
    eprintln!("Choosing {budget} exceptions for {} openings ({:?}). {} complete, {threads} threads.",
        openings.len(), options.scoring, openings.len() - pending.len());

    if pending.is_empty() { return Ok(results.best); }

    // Score one opening per thread. Use 'improve' to try more choices for the winners.
    let plan = budget::Options { budget, choices: 1, threads: 1, ..budget::Options::new(words) };
    run_units(&pending, openings.len(), threads, file, results, false, |id, _| {
        let guesses = openings[id].clone();
        let score = budget::optimize(&guesses, None, answers, valid, guesses.len() + 2, &plan).unwrap().score;
        Results { ranked: 1, best: vec![Opening { guesses, score }] }
    }, |_| {})
}

// ---- Estimate openings ----

struct Screen<'a> {
    valid: &'a Vec<Word>,
    count: usize,                  // Words which can be guessed randomly.
    is_answer: Vec<bool>,          // Which of those are answers?
    responses: Vec<u8>,            // For each valid guess, the response for each random word.
    estimates: Vec<f64>,           // Estimated turns for an answer with this many matching words.
}

const WIN: usize = 242;

impl Screen<'_> {
    fn new<'a>(answers: &[Word], valid: &'a Vec<Word>, words: &[Word], threads: usize) -> Screen<'a> {
        let actual: HashSet<Word> = answers.iter().copied().collect();

        // Number the possible responses from 0 to 242 to fit each in a byte.
        let mut numbers = [0u8; response::ALL_GREEN as usize + 1];
        for (value, number) in numbers.iter_mut().enumerate() {
            *number = (0..5).rev().fold(0, |n, tile| n * 3 + ((value >> (2 * tile)) & 3).min(2) as u8);
        }

        let mut responses = vec![0; valid.len() * words.len()];
        let rows = valid.len().div_ceil(threads);
        thread::scope(|scope| {
            for (guesses, part) in valid.chunks(rows).zip(responses.chunks_mut(rows * words.len())) {
                let numbers = &numbers;
                scope.spawn(move || {
                    for (guess, row) in guesses.iter().zip(part.chunks_mut(words.len())) {
                        for (word, number) in words.iter().zip(row) {
                            *number = numbers[Response::score(*guess, *word).value as usize];
                        }
                    }
                });
            }
        });

        Screen {
            valid,
            count: words.len(),
            is_answer: words.iter().map(|w| actual.contains(w)).collect(),
            responses,
            estimates: (0..=words.len()).map(|n| 1.0 + (n.max(1) as f64).log2() / 2.0).collect(),
        }
    }

    fn row(&self, guess: usize) -> &[u8] {
        &self.responses[guess * self.count..][..self.count]
    }

    /// Estimate the turns to solve the answers in a cluster with this guess and then random play.
    fn estimate(&self, guess: usize, cluster: &[usize], counts: &mut [(usize, usize); 243]) -> f64 {
        let row = self.row(guess);
        let mut turns = 0.0;

        for word in cluster {
            let count = &mut counts[row[*word] as usize];
            count.0 += 1;
            if self.is_answer[*word] { count.1 += 1; turns += 1.0; }
        }

        counts[WIN] = (0, 0);
        for word in cluster {
            let (words, answers) = std::mem::take(&mut counts[row[*word] as usize]);
            if answers > 0 { turns += answers as f64 * self.estimates[words]; }
        }

        turns
    }

    /// Return openings to score, best estimate first.
    fn openings(&self, initial: &[Word], budget: usize, threads: usize) -> Vec<Vec<Word>> {
        // Unless there's a fixed first word, keep the ones which split the words best on their own.
        let mut firsts: Vec<usize> = (0..self.valid.len()).filter(|i| initial.is_empty() || self.valid[*i] == initial[0]).collect();
        if firsts.len() > FIRST_WORDS {
            let all: Vec<usize> = (0..self.count).collect();
            firsts.sort_by_cached_key(|i| (self.estimate(*i, &all, &mut [(0, 0); 243]) * 1e6) as u64);
            firsts.truncate(FIRST_WORDS);
        }

        eprintln!("Estimating {} first words with every second word, {threads} threads.", firsts.len());

        let next = AtomicUsize::new(0);
        let mut openings: Vec<(f64, Vec<Word>)> = thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 0..threads {
                workers.push(scope.spawn(|| {
                    let mut openings = Vec::new();
                    while let Some(&first) = firsts.get(next.fetch_add(1, Relaxed)) {
                        openings.extend(self.second_words(first, budget));
                    }

                    openings
                }));
            }

            workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
        });

        openings.sort_by(|l, r| l.0.total_cmp(&r.0).then_with(|| l.1.cmp(&r.1)));
        openings.into_iter().map(|(_, guesses)| guesses).collect()
    }

    /// Find the best standard second words, assuming half of the budget replaces them where another word helps most.
    /// The other half usually goes to third and fourth guesses, which are too slow to estimate here.
    fn second_words(&self, first: usize, budget: usize) -> Vec<(f64, Vec<Word>)> {
        let mut clusters = vec![Vec::new(); WIN];
        for (word, response) in self.row(first).iter().enumerate() {
            if *response as usize != WIN { clusters[*response as usize].push(word); }
        }

        // Skip situations without an answer and the ones left to guess randomly. Those cost the same for every second word.
        let mut fixed = 0.0;
        clusters.retain(|cluster| {
            let answers = cluster.iter().filter(|w| self.is_answer[**w]).count();
            if cluster.len() <= 2 { fixed += (answers * (cluster.len() + 1)) as f64 / 2.0; }
            answers > 0 && cluster.len() > 2
        });

        let mut counts = [(0, 0); 243];
        let mut turns = vec![Vec::with_capacity(clusters.len()); self.valid.len()];
        let mut best = vec![f64::INFINITY; clusters.len()];
        for (guess, turns) in turns.iter_mut().enumerate() {
            for (cluster, best) in clusters.iter().zip(best.iter_mut()) {
                let estimate = self.estimate(guess, cluster, &mut counts);
                *best = best.min(estimate);
                turns.push(estimate);
            }
        }

        let mut openings: Vec<(f64, Vec<Word>)> = turns.iter().enumerate().map(|(guess, turns)| {
            let mut saved: Vec<f64> = turns.iter().zip(&best).map(|(turns, best)| turns - best).collect();
            saved.sort_unstable_by(|l, r| r.total_cmp(l));

            let total = fixed + turns.iter().sum::<f64>() - saved.iter().take(budget / 2).sum::<f64>();
            (total, vec![self.valid[first], self.valid[guess]])
        }).collect();

        openings.sort_by(|l, r| l.0.total_cmp(&r.0).then_with(|| l.1.cmp(&r.1)));
        openings.truncate(SECOND_WORDS);
        openings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{w, wv};

    #[test]
    fn estimate_matches_responses() {
        let answers = wv("digit, fight, might");
        let words = wv("bight, digit, dixit, fight, might");
        let screen = Screen::new(&answers, &words, &words, 2);

        // MIGHT is right for one of the answers. It leaves DIGIT alone and FIGHT with BIGHT.
        let turns = screen.estimate(4, &[0, 1, 2, 3, 4], &mut [(0, 0); 243]);
        assert_eq!(turns, 3.0 + 1.0 + 1.5);
    }

    #[test]
    fn scores_include_exceptions() {
        let answers = wv("digit, fight, might, tight, wight, crust, roast, roost, stork");
        let mut valid = answers.clone();
        valid.extend(wv("clint, soare, dumpy, timid, tumid, fowth, torus"));
        valid.sort();

        let options = Options { scoring: Scoring::RandomValid, budget: Some(2), keep: 8, threads: 3, ..Options::default() };
        let best = super::super::find_best(&answers, &valid, &Vec::new(), 2, &options).unwrap();

        // Every score should match choosing exceptions for that opening alone.
        assert_eq!(best.len(), 8);
        let plan = budget::Options { budget: 2, choices: 1, ..budget::Options::new(&valid) };
        for opening in &best {
            assert_eq!(opening.score, budget::optimize(&opening.guesses, None, &answers, &valid, 4, &plan).unwrap().score);
        }

        // Keep a fixed first word.
        let best = super::super::find_best(&answers, &valid, &wv("clint"), 1, &options).unwrap();
        assert!(best.iter().all(|o| o.guesses[0] == w("clint")));
    }
}
