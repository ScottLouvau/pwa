use crate::{rank::{self, Score, Scoring}, response::{Response, ResponseSet}, word::Word};
use std::{collections::{HashMap, HashSet}, fs::File, io, path::Path, sync::{atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed}, mpsc}, thread};

mod budgeted;
mod checkpoint;

const BEST_COUNT: usize = 20;

// ---- Search inputs and results ----

pub struct Options<'a> {
    pub scoring: Scoring,
    pub threads: usize,
    pub checkpoint: Option<&'a Path>,
    pub budget: Option<usize>,          // Rank two word openings with this many exceptions instead of none.
    pub keep: usize,                    // With a budget, how many openings to score after estimating the rest.
    pub normal: Option<&'a Vec<Word>>,  // Words to guess randomly for RandomNormal, including every answer.

    // Optional filters on the new guesses. None of these change the random guess pool.
    pub after: Option<Word>,        // First candidate to include.
    pub cutoff: f64,                // Minimum number of distinct answer clusters.
    pub ratio: f64,                 // Raise the cutoff to this fraction of the most clusters seen.
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            scoring: Scoring::RandomValid,
            threads: thread::available_parallelism().map_or(1, |n| n.get()),
            checkpoint: None,
            budget: None,
            keep: 100,
            normal: None,
            after: None,
            cutoff: 0.0,
            ratio: 0.0,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Opening {
    pub guesses: Vec<Word>,
    pub score: Score,
}

#[derive(Default)]
struct Results {
    ranked: usize,                 // How many combinations did we finish scoring?
    best: Vec<Opening>,            // Up to BEST_COUNT combinations, best first.
}

impl Results {
    fn add(&mut self, opening: Opening) {
        // Prefer fewer turns, then more letters found. Use word order to break remaining
        // ties the same way regardless of which worker finishes first.
        let index = self.best.partition_point(|other| {
            other.score.turns.total_cmp(&opening.score.turns)
                .then_with(|| opening.score.letters_found.cmp(&other.score.letters_found))
                .then_with(|| other.guesses.cmp(&opening.guesses))
                .is_lt()
        });

        if index < BEST_COUNT {
            self.best.insert(index, opening);
            self.best.truncate(BEST_COUNT);
        }
    }

    fn merge(&mut self, other: Results) {
        self.ranked += other.ranked;

        // A guess outside the top N in its own unit can't be in the top N overall.
        for opening in other.best {
            self.add(opening);
        }
    }

    fn limit(&self) -> f64 {
        // Wait until the list fills up before rejecting any guesses based on turns.
        if self.best.len() < BEST_COUNT {
            f64::INFINITY
        } else {
            self.best[BEST_COUNT - 1].score.turns
        }
    }
}

// ---- Divide the combinations among workers ----

struct Work {
    first: Option<Word>,           // For multi-word searches, fix the first new guess in this unit.
    options: Vec<Word>,            // Candidates for the remaining guesses.
}

struct Search<'a> {
    answers: &'a Vec<Word>,
    answer_set: HashSet<Word>,     // Quickly check which valid words can be answers.
    words: &'a Vec<Word>,          // All words eligible for random guessing.
    initial: &'a Vec<Word>,        // Fixed guesses to play in the order given.
    count: usize,                  // Number of guesses to add.
    scoring: Scoring,

    cutoff: f64,                   // Starting cluster cutoff for each work unit.
    ratio: f64,
    limit: AtomicU64,              // Shared turn limit, stored as the bits of an f64.
}

/// Keep work boundaries independent of the thread count and of completion order.
fn work_units(valid: &[Word], initial: &[Word], count: usize, options: &Options) -> Vec<Work> {
    // Exclude letters from the opening and, for short openings, a few rare letters.
    let mut used = 0;
    for word in initial {
        used |= word.letters_in_word();
    }

    if initial.len() < 2 { used |= crate::w("vzxqj").letters_in_word(); }

    // Allow repeated letters when looking for a single guess after three or more standards.
    let distinct = count > 1 || initial.len() <= 2;
    let candidates: Vec<Word> = valid.iter().copied().filter(|word| {
        options.after.is_none_or(|after| *word >= after) &&
            (!distinct || (!word.has_repeat_letters() && used & word.letters_in_word() == 0))
    }).collect();

    let mut work = Vec::new();

    if count == 1 {
        // An exact continuation can be expensive even for a single candidate.
        let size = if options.scoring == Scoring::Predicted { 32 } else { 1 };

        for chunk in candidates.chunks(size) {
            work.push(Work { first: None, options: chunk.to_vec() });
        }
    } else {
        // Consider each combination once by picking the remaining words from later in the list.
        for (i, first) in candidates.iter().enumerate() {
            let letters = first.letters_in_word();
            let remaining: Vec<Word> = candidates[i+1..].iter().copied()
                .filter(|w| letters & w.letters_in_word() == 0).collect();

            if remaining.is_empty() { continue; }

            // A single first word can leave many expensive pairs to score. Split these
            // into batches so other threads can help and progress can be saved sooner.
            if count == 2 && matches!(options.scoring, Scoring::RandomNormal | Scoring::RandomValid) {
                for chunk in remaining.chunks(32) {
                    work.push(Work { first: Some(*first), options: chunk.to_vec() });
                }
            } else {
                work.push(Work { first: Some(*first), options: remaining });
            }
        }
    }

    work
}

/// Find the best groups of 'count' guesses to play after 'initial'.
/// Resume completed work if the checkpoint already exists.
pub fn find_best(answers: &Vec<Word>, valid: &Vec<Word>, initial: &Vec<Word>, count: usize, options: &Options) -> io::Result<Vec<Opening>> {
    if count == 0 || count > 6 || initial.len() + count > 6 || options.threads == 0 ||
        !options.cutoff.is_finite() || options.cutoff < 0.0 || !(0.0..=1.0).contains(&options.ratio) {
        return Err(io::Error::other("Expected 1-6 total guesses, positive threads, nonnegative cutoff and ratio in 0..=1."));
    }

    // Only the random guess pool changes between modes. Any valid word can be a planned guess.
    let words = match options.scoring {
        Scoring::RandomValid => valid,
        Scoring::RandomNormal => options.normal.ok_or_else(|| io::Error::other("RandomNormal needs a list of normal words."))?,
        _ => answers,
    };

    if let Some(budget) = options.budget {
        return budgeted::find_best(answers, valid, initial, count, words, budget, options);
    }

    // Unit indices are also checkpoint IDs. Rebuild them in the original order.
    let work = work_units(valid, initial, count, options);
    let mut results = Results::default();
    let mut done = vec![false; work.len()];

    // Recover completed units and their best guesses before assigning work.
    let file = match options.checkpoint {
        Some(path) => Some(checkpoint::open(path, answers, valid, initial, count, options, &mut done, &mut results)?),
        None => None,
    };

    let mut pending: Vec<usize> = (0..work.len()).filter(|i| !done[*i]).collect();
    let completed = work.len() - pending.len();
    let threads = options.threads.min(pending.len());

    eprintln!("Finding {count} after {initial:?} ({:?}). {completed}/{} units complete, {threads} threads.", options.scoring, work.len());

    if pending.is_empty() { return Ok(results.best); }

    let mut cutoff = options.cutoff;

    // With one word left, a cheap answer-only pass can put promising guesses first
    // and establish a single ratio cutoff before the expensive parallel scoring.
    if count == 1 && (options.ratio > 0.0 || matches!(options.scoring, Scoring::RandomNormal | Scoring::RandomValid)) {
        let prefix = prefix_responses(answers, initial);
        let mut sizes = HashMap::new();
        let mut counts = vec![0; work.len()];

        // When resuming with a ratio, include completed guesses in the cluster maximum.
        // Only unfinished units will have their turns scored.
        for (id, unit) in work.iter().enumerate() {
            if done[id] && options.ratio == 0.0 { continue; }

            for guess in &unit.options {
                let count = count_clusters(&prefix, answers.len(), *guess, &mut sizes);
                counts[id] = counts[id].max(count);
                cutoff = cutoff.max(count as f64 * options.ratio);
            }
        }

        pending.sort_by_key(|id| std::cmp::Reverse(counts[*id]));
    }

    if cutoff > 0.0 || options.ratio > 0.0 {
        eprintln!("Heuristic cluster cutoff {cutoff:.2}, ratio {}.", options.ratio);
    }

    // Share the full word lists and start with the turn limit from any saved results.
    let search = Search {
        answers,
        answer_set: answers.iter().copied().collect(),
        words,
        initial,
        count,
        scoring: options.scoring,

        cutoff,
        ratio: options.ratio,
        limit: AtomicU64::new(results.limit().to_bits()),
    };

    let run = |id: usize, cache: &mut _| search.run(&work[id], cache);
    run_units(&pending, work.len(), threads, file, results, true, run, |results| {
        search.limit.store(results.limit().to_bits(), Relaxed);
    })
}

/// Run the pending units on several threads, saving each one as it finishes.
fn run_units(pending: &[usize], total: usize, threads: usize, mut file: Option<File>, mut results: Results,
    show_scored: bool, run: impl Fn(usize, &mut HashMap<Vec<Word>, f64>) -> Results + Sync, merged: impl Fn(&Results)) -> io::Result<Vec<Opening>> {
    let mut completed = total - pending.len();

    // Only the coordinator updates the global winners and writes complete units.
    let next = AtomicUsize::new(0);
    thread::scope(|scope| -> io::Result<()> {
        let (send, receive) = mpsc::sync_channel(threads);

        // Each thread keeps its own cache and takes another unit as soon as it finishes.
        for _ in 0..threads {
            let send = send.clone();
            let (next, run) = (&next, &run);

            scope.spawn(move || {
                let mut cache = HashMap::new();

                while let Some(&id) = pending.get(next.fetch_add(1, Relaxed)) {
                    let unit = run(id, &mut cache);
                    if send.send((id, unit)).is_err() { break; }
                }
            });
        }

        // Release the original sender so the loop below ends when the last worker exits.
        drop(send);
        for (id, unit) in receive {
            // Record the complete unit before using its scores to prune later work.
            if let Some(file) = &mut file {
                checkpoint::append(file, id, &unit)?;
            }

            // A worker reading an older limit may score extra guesses, but can't miss a winner.
            results.merge(unit);
            merged(&results);

            completed += 1;
            if completed % (total / 100).max(1) == 0 || completed == total {
                // Filters and the turn limit can rule out guesses, unless every unit is always scored.
                if show_scored {
                    eprintln!("{completed}/{total} units, {} scored.", results.ranked);
                } else {
                    eprintln!("{completed}/{total} units");
                }
            }
        }

        Ok(())
    })?;

    Ok(results.best)
}

// ---- Score combinations within one work unit ----

/// Save the responses for every word except those solved by the fixed guesses.
fn prefix_responses(words: &[Word], guesses: &[Word]) -> Vec<(Word, ResponseSet)> {
    words.iter().filter(|w| !guesses.contains(w)).map(|w| {
        let mut key = ResponseSet::new();
        for guess in guesses {
            key.push(Response::score(*guess, *w));
        }

        (*w, key)
    }).collect()
}

fn count_clusters(prefix: &[(Word, ResponseSet)], answer_count: usize, guess: Word, sizes: &mut HashMap<ResponseSet, usize>) -> usize {
    // Include solved games in the historical cluster cutoff, but exclude them from continuation costs.
    let mut solved = answer_count - prefix.len();
    sizes.clear();

    for &(answer, mut key) in prefix {
        if answer == guess {
            solved += 1;
            continue;
        }

        key.push(Response::score(guess, answer));
        *sizes.entry(key).or_insert(0) += 1;
    }

    sizes.len() + solved
}

impl Search<'_> {
    fn run(&self, unit: &Work, cache: &mut HashMap<Vec<Word>, f64>) -> Results {
        // Start each unit with its own cluster cutoff so thread scheduling cannot change the results.
        let mut guesses = self.initial.clone();
        guesses.extend(unit.first);

        let mut results = Results::default();
        let mut cutoff = self.cutoff;

        self.recurse(&mut guesses, &unit.options, &mut cutoff, cache, &mut results);

        results
    }

    fn recurse(&self, guesses: &mut Vec<Word>, candidates: &[Word], cutoff: &mut f64,
        cache: &mut HashMap<Vec<Word>, f64>, results: &mut Results) {
        // Until one guess is left, pick a word and remove any remaining words sharing its letters.
        if guesses.len() + 1 < self.initial.len() + self.count {
            let mut remaining = Vec::new();
            for (i, guess) in candidates.iter().enumerate() {
                let letters = guess.letters_in_word();
                remaining.clear();
                remaining.extend(candidates[i+1..].iter().copied().filter(|w| letters & w.letters_in_word() == 0));

                if remaining.is_empty() { continue; }

                guesses.push(*guess);
                self.recurse(guesses, &remaining, cutoff, cache, results);
                guesses.pop();
            }

            return;
        }

        // Reuse prefix responses across the final choices. All-green games end immediately.
        let answers = prefix_responses(self.answers, guesses);
        let mut words = None;
        let mut sizes = HashMap::new();
        let mut clusters = HashMap::new();

        // Few openings share the guesses before the last one after ordering, except when adding one guess.
        let mut early = Vec::new();
        let mut early_opening = Vec::new();

        // First count the answer clusters. Avoid splitting the full dictionary for guesses below the cutoff.
        for guess in candidates {
            let count = count_clusters(&answers, self.answers.len(), *guess, &mut sizes) as f64;
            if count < *cutoff { continue; }
            *cutoff = cutoff.max(count * self.ratio);

            // Order only the new words. Their response partition is independent of order,
            // but playing possible answers first saves turns on early wins.
            let mut opening = guesses.clone();
            opening.push(*guess);
            opening[self.initial.len()..].sort_unstable_by_key(|w| (!self.answer_set.contains(w), *w));

            // Find the games which leave few enough words to guess before the last opening guess.
            let last = opening.len() - 1;
            if early_opening != opening[..last] {
                early = rank::early_games(self.words, &self.answer_set, &opening);
                early_opening = opening[..last].to_vec();
            }

            let mut score = rank::score_fixed(self.answers, &opening, &early);

            // Either the local or the overall top N can rule this guess out. A tie can still win on letters.
            let limit = f64::from_bits(self.limit.load(Relaxed)).min(results.limit());

            // Those games are already scored, so remove them from the clusters after the last guess.
            let early_key = |word: Word| {
                let mut key = ResponseSet::new();
                for guess in guesses.iter().chain([guess]) { key.push(Response::score(*guess, word)); }
                key
            };

            // The quick estimate only needs the number of answers in each cluster.
            if self.scoring == Scoring::Predicted {
                for game in early.iter().filter(|e| !opening.contains(&e.word)) {
                    let key = early_key(game.word);
                    *sizes.get_mut(&key).unwrap() -= 1;
                    if sizes[&key] == 0 { sizes.remove(&key); }
                }

                score.turns += crate::cluster_vector::ClusterVector::from_counts(&sizes).total_turns_predicted() as f64;
            } else {
                // For exact scoring, group the possible random guesses by response.
                // Ignore responses no actual answer could have given.
                clusters.clear();
                for &(word, mut key) in words.get_or_insert_with(|| prefix_responses(self.words, guesses)).iter() {
                    if word == *guess { continue; }

                    key.push(Response::score(*guess, word));
                    if let Some(&count) = sizes.get(&key) {
                        clusters.entry(key).or_insert_with(|| (count, Vec::new())).1.push(word);
                    }
                }

                for game in early.iter().filter(|e| !opening.contains(&e.word)) {
                    if let Some((count, words)) = clusters.get_mut(&early_key(game.word)) {
                        words.retain(|w| *w != game.word);
                        if game.is_answer { *count -= 1; }
                    }
                }

                // The fixed guesses are already charged. Stop if the remaining turns must exceed the difference.
                let remaining = clusters.drain().map(|(_, cluster)| cluster).collect();
                let Some(turns) = rank::score_remaining(remaining, &self.answer_set, limit - score.turns, cache) else {
                    continue;
                };

                score.turns += turns;
            }

            results.ranked += 1;
            if score.turns <= limit {
                results.add(Opening { guesses: opening, score });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{w, wv};
    use std::fs;

    #[test]
    fn search_scoring() {
        let answers = Word::parse_file(Path::new("../data/2315/answers.txt"));
        let guesses = wv("clint, parse, soare, primy");
        let options = Options { scoring: Scoring::RandomAnswers, ..Options::default() };

        let best = find_best(&answers, &guesses, &Vec::new(), 2, &options).unwrap();
        assert_eq!(best[0].guesses, wv("parse, clint"));

        // This matches simulated games. Some stop to guess before CLINT.
        assert_eq!(best[0].score.turns as usize, 8494);
        assert_eq!(best[0].score, rank::score_opening(&answers, &guesses, &best[0].guesses, options.scoring));
    }

    #[test]
    fn disjoint_words_and_fixed_prefix() {
        let answers = wv("dumpy, crust, purse");
        let valid = wv("clint, soare, dumpy, crust, purse, curst");

        // DUMPY can win on turn one, so prefer it first when all three words are new.
        let results = find_best(&answers, &valid, &Vec::new(), 3, &Options::default()).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].guesses, wv("dumpy, clint, soare"));
        assert_eq!(results[0].score, rank::score_opening(&answers, &valid, &results[0].guesses, Scoring::RandomValid));

        // Preserve the fixed opening even when another ordering scores better.
        let results = find_best(&answers, &valid, &wv("clint"), 2, &Options::default()).unwrap();
        assert_eq!(results[0].guesses, wv("clint, dumpy, soare"));
    }

    #[test]
    fn after_only_filters_candidates() {
        let answers = wv("crust");
        let valid = wv("clint, crust, curst, soare");
        let options = Options { after: Some(w("soare")), ..Options::default() };

        // Only SOARE is a candidate, but CRUST and CURST are still possible random guesses.
        let best = find_best(&answers, &valid, &wv("clint"), 1, &options).unwrap();
        assert_eq!(best.len(), 1);
        assert_eq!(best[0].score.turns, 2.5);
    }

    #[test]
    fn compare_with_exhaustive_scoring() {
        let valid = wv("clint, soare, dumpy, bight, dight, digit, dixit, fight, fixit, hight, immit, kight, might, pight, pipit, qubit, tight, wight, zizit, timid, tumid, fowth, crust, curst, roast, stork, sorts, roost, torus, roots");
        let answers = wv("digit, fight, might, tight, wight, crust, roast, roost, stork");
        let initial = wv("clint, soare, dumpy");

        let mut normal = answers.clone();
        normal.extend(wv("bight, dixit, pipit, qubit, timid, roots, torus"));

        for scoring in [Scoring::Predicted, Scoring::RandomAnswers, Scoring::RandomNormal, Scoring::RandomValid] {
            let words = if scoring == Scoring::RandomNormal { &normal } else { &valid };

            // Score each opening separately without using the search cutoffs or shared cache.
            let mut expected = Vec::new();
            for guess in &valid {
                let mut guesses = initial.clone();
                guesses.push(*guess);
                let score = rank::score_opening(&answers, words, &guesses, scoring);
                expected.push(Opening { guesses, score });
            }

            expected.sort_by(|l, r| l.score.turns.total_cmp(&r.score.turns)
                .then_with(|| r.score.letters_found.cmp(&l.score.letters_found))
                .then_with(|| l.guesses.cmp(&r.guesses)));
            expected.truncate(BEST_COUNT);

            // The order, tie breaks and scores should agree for any number of workers.
            for threads in [1, 4] {
                let options = Options { scoring, threads, normal: Some(&normal), ..Options::default() };
                assert_eq!(find_best(&answers, &valid, &initial, 1, &options).unwrap(), expected);
            }
        }
    }

    #[test]
    fn interrupted_checkpoint() {
        let path = std::env::temp_dir().join(format!("wordle-{}-{}.search", std::process::id(), rand::random::<u64>()));
        let answers = wv("digit, fight, might, tight, wight");
        let valid = wv("clint, soare, digit, fight, might, tight, wight, parse, pares, spare, proud, dodge, rased, purer");
        let initial = wv("clint");
        let mut options = Options { threads: 3, checkpoint: Some(&path), ..Options::default() };

        let expected = find_best(&answers, &valid, &initial, 1, &options).unwrap();
        let complete = fs::read_to_string(&path).unwrap();
        assert!(complete.lines().count() > 3);

        // Retain a non-contiguous subset of the records and interrupt the last write.
        let mut partial = String::new();
        for line in complete.lines().step_by(2) {
            partial += line;
            partial.push('\n');
        }
        fs::write(&path, partial.clone() + "2 1 3.").unwrap();

        // Resume with fewer threads. Completed records should remain intact and appear only once.
        options.threads = 1;
        assert_eq!(find_best(&answers, &valid, &initial, 1, &options).unwrap(), expected);

        let resumed = fs::read_to_string(&path).unwrap();
        assert!(resumed.starts_with(&partial));
        assert_eq!(resumed.lines().count(), complete.lines().count());
        assert_eq!(find_best(&answers, &valid, &initial, 1, &options).unwrap(), expected);

        // A different scoring mode must reject the checkpoint without changing it.
        options.scoring = Scoring::Predicted;
        assert!(find_best(&answers, &valid, &initial, 1, &options).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), resumed);

        fs::remove_file(path).unwrap();
    }
}
