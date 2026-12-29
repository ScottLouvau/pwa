use std::{cmp::Reverse, collections::{HashMap, HashSet}, sync::atomic::{AtomicUsize, Ordering::Relaxed}, thread};
use crate::{bit_vector_slice::BitVectorSlice, word::Word, rank, response::{Response, ResponseSet}, clubs::Clubs, wordle_tree::{WordleTree, WordleGuess}, cluster_vector::ClusterVector};

pub const MIN_TOTAL_TURNS_IMPROVEMENT: f64 = 3.0;

pub mod budget;

// ---- best_all ----

/// Show where the first guess from an optimal strategy improves on the last standard guess.
pub fn recommended_strategy(guesses: &Vec<Word>, next_guess: Word, answers: &Vec<Word>, valid: &Vec<Word>) -> String {
    // Split on the guesses before the one we want to replace.
    let mut map = HashMap::new();
    rank::split_all(&answers, &guesses, ResponseSet::new(), &mut map);

    // Consider the largest situations first.
    let mut clusters: Vec<(ResponseSet, Vec<Word>)> = map.into_iter().collect();
    clusters.sort_by(|l, r| r.1.len().cmp(&l.1.len()));

    let mut result = String::new();
    for (responses, cluster_words) in clusters.iter() {
        if cluster_words.len() < 4 { continue; }

        let first = cluster_words[0];
        let count = cluster_words.len();

        // Limit the size of the full strategy search in best_all.
        if count > 63 {
            result += &format!("SKIP {first}, {count}\n");
            continue;
        }

        let next = Some(next_guess); // if responses.known_count() < 3 { Some(next_guess) } else { None };

        if let Some(choice) = run_best_turns(cluster_words, next, &valid) {
            result += &format!("{} ({first}, {count})\n    -> {choice}\n", responses.to_knowns(guesses));

            // for word in cluster_words {
            //     result += &format!("    {}\n", word);
            // }

            result += "\n";
        }
    }

    result
}

fn run_best_turns(words: &Vec<Word>, next_guess: Option<Word>, valid: &Vec<Word>) -> Option<String> {
    let clubs = Clubs::new(&words, valid);
    let within = clubs.all_vector();

    // Choose the next guess assuming optimal play all the way down.
    let mut choices = HashMap::new();
    clubs.count_best_turns(clubs.all_vector(), &mut choices);

    let mut tree = WordleTree::new_sentinel();
    clubs.best_strategy(within, &choices, false, &mut tree);

    // Compare that guess to the standard assuming random play after either one.
    let next = tree.take_first_child();
    if let Some(next) = next {
        if let WordleGuess::Specific(guess) = next.next_guess {
            let cv = ClusterVector::from_bits(&clubs.split(guess, within));
            let outer_turns = clubs.count_random_turns_after(within, guess);

            if let Some(next_guess) = next_guess {
                let standard_outer_turns = clubs.count_random_turns_after(within, next_guess);
                let std_cv = ClusterVector::from_bits(&clubs.split(next_guess, within));

                if outer_turns <= standard_outer_turns - MIN_TOTAL_TURNS_IMPROVEMENT {
                    return Some(format!("{guess}  {outer_turns:2.1}  {cv}\n    vs {next_guess}  {standard_outer_turns:2.1}  {std_cv}"));
                } 
            } else {
                let standard_outer_turns = clubs.count_random_turns(within);
                
                if outer_turns <= standard_outer_turns - MIN_TOTAL_TURNS_IMPROVEMENT {
                    return Some(format!("{guess}  {outer_turns:2.1}  {cv}\n    vs *      {standard_outer_turns:2.1}"));
                }
            }
        }
    }
    
    None
}

// ---- improve ----

// One change for a specific sequence of responses. Both turn counts include every answer in that situation.
struct Improvement {
    situation: String,
    answers: usize,
    words: usize,
    before: f64,
    guess: Word,
    after: f64,
    choices: Vec<Word>,            // The best guesses found, starting with 'guess'.
}

impl Improvement {
    // Rank changes by total turns saved across the answer set.
    fn saved(&self) -> f64 {
        self.before - self.after
    }

    // Rank difficult situations by the average remaining turns for one game.
    fn difficulty(&self) -> f64 {
        self.before / self.answers as f64
    }

    fn row(&self) -> String {
        format!("{:6.2}  {:3} {:5}  {:5.2} -> {:5.2}  {}  {}\n", self.saved(), self.answers, self.words,
            self.difficulty(), self.after / self.answers as f64, self.guess, self.situation)
    }
}

/// Compare changing the last standard guess with adding rules after all standards.
/// The two lists are alternatives. Replacing a guess changes all its descendants.
pub fn improve(guesses: &Vec<Word>, answers: &Vec<Word>, valid: &Vec<Word>, minimum: f64, options: &budget::Options) -> String {
    let depth = options.depth.unwrap_or(guesses.len() + 1);
    let words = options.words;
    let shortlist = options.shortlist;
    let mut replacements = Vec::new();
    let mut additions = Vec::new();
    let mut followups = Vec::new();

    let mut prefix = guesses.clone();
    let last = prefix.pop().unwrap();

    // Find answer-bearing situations before the last standard guess. Keep valid-only
    // words in each situation, but remove games already won by earlier guesses.
    // Skip situations with only one or two words left. The player always guesses those.
    let mut by_answer = HashMap::new();
    let mut by_word = HashMap::new();
    rank::split_all(answers, &prefix, ResponseSet::new(), &mut by_answer);
    rank::split_all(words, &prefix, ResponseSet::new(), &mut by_word);

    let situations: Vec<_> = by_answer.into_iter().filter(|(responses, cluster)| {
        !prefix.contains(&cluster[0]) && !rank::guess_now(&by_word[responses])
    }).collect();
    let changes = parallel(&situations, options.threads, |(responses, _)| by_word[responses].len(), |(responses, cluster)| {
        let mut replacements = Vec::new();
        let mut additions = Vec::new();
        let mut followups = Vec::new();

        let possible = &by_word[responses];

        // Try replacing the last standard guess. Always keep the first guess fixed.
        if !prefix.is_empty() {
            let replacement = best_change(cluster, possible, valid, &prefix, Some(last), options, 1);
            replacements.push(replacement);
        }

        // Keep the standard guess and see when an extra planned guess would help.
        for (child, matching) in children(cluster, possible, last) {
            if rank::guess_now(&matching) { continue; }

            let addition = best_change(&child, &matching, valid, guesses, None, options, 1);

            // If the extra guess helps, see which of its responses justify a follow-up.
            if depth > guesses.len() + 1 && addition.saved() > 0.000001 {
                let mut extended = guesses.clone();
                extended.push(addition.guess);

                for (next, remaining) in children(&child, &matching, addition.guess) {
                    if rank::guess_now(&remaining) { continue; }

                    let mut item = best_change(&next, &remaining, valid, &extended, None, options, 1);

                    // Include the extra guess just before its response in the report.
                    item.situation.insert_str(addition.situation.len(), &format!(" ({})", addition.guess));
                    followups.push(item);
                }
            }

            additions.push(addition);
        }

        (replacements, additions, followups)
    });

    for (replacement, addition, followup) in changes {
        replacements.extend(replacement);
        additions.extend(addition);
        followups.extend(followup);
    }

    // Show the savings for each kind of change separately.
    let mut result = format!("Opening {guesses:?} ({}). Savings are total turns. Before and after are average remaining turns.\n", options.mode);
    result += &format!("Show changes saving at least {minimum:.2} turns. Replacement and addition savings overlap.\n");

    if shortlist > 0 {
        result += &format!("Above {} matching words, evaluate the top {shortlist} estimated guesses plus the standard. Use --shortlist 0 for exhaustive scoring.\n", BitVectorSlice::CAPACITY);
    }

    if !prefix.is_empty() {
        result += &report(&format!("Replace {last} after {prefix:?}"), &mut replacements, minimum);
    }

    result += &report(&format!("Add guess {} after {guesses:?}", guesses.len() + 1), &mut additions, minimum);

    if depth > guesses.len() + 1 {
        result += &report(&format!("Add guess {} after the suggested guess (shown in parentheses)", guesses.len() + 2), &mut followups, minimum);
    }

    // Show the hardest situations even if no single guess saves enough turns to make the list above.
    additions.sort_by(|l, r| r.difficulty().total_cmp(&l.difficulty()).then_with(|| l.situation.cmp(&r.situation)));
    result += &format!("\nHardest situations after {guesses:?} (top 20)\n{HEADER}");
    for item in additions.iter().take(20) {
        result += &item.row();
    }

    result
}

const HEADER: &str = " Saved  Ans Words  Before   After  Guess  Responses\n";

fn report(title: &str, items: &mut Vec<Improvement>, minimum: f64) -> String {
    items.sort_by(|l, r| r.saved().total_cmp(&l.saved()).then_with(|| l.situation.cmp(&r.situation)));

    let mut result = format!("\n{title}\n{HEADER}");
    for item in items.iter().take_while(|i| i.saved() > 0.000001 && i.saved() >= minimum) {
        result += &item.row();
    }

    result
}

/// Score items on several threads, starting with the largest. Return the results in the original order.
fn parallel<T: Sync, R: Send>(items: &[T], threads: usize, size: impl Fn(&T) -> usize, score: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if threads <= 1 { return items.iter().map(score).collect(); }

    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|i| Reverse(size(&items[*i])));

    let next = AtomicUsize::new(0);
    let mut results: Vec<(usize, R)> = thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..threads.min(items.len()) {
            workers.push(scope.spawn(|| {
                let mut done = Vec::new();
                while let Some(&i) = order.get(next.fetch_add(1, Relaxed)) {
                    done.push((i, score(&items[i])));
                }

                done
            }));
        }

        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });

    results.sort_unstable_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, result)| result).collect()
}

// ---- Evaluate one situation ----

/// Split both lists by response, dropping wins and responses no actual answer could give.
fn children(answers: &Vec<Word>, words: &Vec<Word>, guess: Word) -> Vec<(Vec<Word>, Vec<Word>)> {
    let mut by_answer = HashMap::new();
    let mut by_word = HashMap::new();
    rank::split(answers, guess, &mut by_answer);
    rank::split(words, guess, &mut by_word);

    // Each response to an answer also occurs in the matching word list.
    // Order the children by first answer so scoring and tie breaks are repeatable.
    let mut children: Vec<_> = by_answer.into_iter().map(|(r, a)| (a, by_word.remove(&r).unwrap())).collect();
    children.sort_unstable_by_key(|(answers, _)| answers[0]);

    children
}

/// Find the best specific guess followed by random play. Compare it with either
/// the planned next guess or random play starting now. Keep up to 'count' of the best guesses.
fn best_change(answers: &Vec<Word>, words: &Vec<Word>, valid: &Vec<Word>, guesses: &Vec<Word>, standard: Option<Word>, options: &budget::Options, count: usize) -> Improvement {
    // Every answer in this situation has the same response to each previous guess.
    let mut situation = String::new();
    let mut used = 0;
    for guess in guesses {
        if !situation.is_empty() { situation.push(' '); }

        used |= guess.letters_in_word();
        situation += &Response::score(*guess, answers[0]).to_knowns_string(guess);
    }

    let actual: HashSet<Word> = answers.iter().copied().collect();

    // Count the answers with each letter which hasn't been guessed yet.
    let mut counts = [0usize; 26];
    for answer in answers {
        let new = answer.letters_in_word() & !used;
        for (letter, count) in counts.iter_mut().enumerate() {
            *count += (new >> letter & 1) as usize;
        }
    }

    // Find the total number of new letters the guess reveals.
    let letters = |guess: Word| {
        let mut seen = 0;
        let mut found = 0;
        for letter in guess.iter_index() {
            if seen & (1u32 << letter) == 0 { found += counts[letter as usize]; }
            seen |= 1u32 << letter;
        }

        found
    };

    // Random play averages the scores of the matching guesses. When trying every
    // valid guess, at least one of them must do as well as playing randomly.
    let mut best: Vec<((i64, Reverse<usize>, Word), f64)> = Vec::new();

    let mut consider = |guess: Word, turns: f64| {
        // Prefer fewer turns after crediting letters, then more letters, then alphabetical order.
        // Round the cost, since adding the same clusters in another order can change the last digits.
        let found = letters(guess);
        let cost = turns - options.letter_value * found as f64;
        let rank = ((cost * 1e8).round() as i64, Reverse(found), guess);

        let index = best.partition_point(|(other, _)| *other < rank);
        if index < count && best.get(index).is_none_or(|(other, _)| *other != rank) {
            best.insert(index, (rank, turns));
            best.truncate(count);
        }
    };

    let before;
    if words.len() <= BitVectorSlice::CAPACITY {
        // Index all possible random guesses. Only the actual answers contribute turns.
        let clubs = Clubs::new(words, valid);
        let within = clubs.all_vector();

        let mut mask = BitVectorSlice::new();
        for (i, word) in words.iter().enumerate() {
            if actual.contains(word) { mask.add(i); }
        }

        // Different guesses often leave the same subsets of words. Score each subset once.
        let mut cache = HashMap::new();
        let mut score = |guess| clubs.count_random_turns_after_for(within, mask, guess, &mut cache);

        before = match standard {
            Some(guess) => score(guess),
            None => clubs.count_random_turns_for(within, mask),
        };

        // A single actual answer can always be played directly, even with many decoys.
        if answers.len() == 1 {
            consider(answers[0], 1.0);
        } else {
            // A planned guess can be any valid word, including an out-of-cluster probe.
            for guess in valid {
                consider(*guess, score(*guess));
            }
        }
    } else {
        // For clusters too large for Clubs, split by response and sum the cost of the children.
        let mut cache = HashMap::new();
        let mut map = HashMap::new();

        let mut score = |guess| {
            rank::split(words, guess, &mut map);

            // Charge one turn per answer for the guess itself, then add the random continuation.
            let remaining = map.values().map(|child| rank::random_turns_for(child, &actual, &mut cache)).sum::<f64>();
            answers.len() as f64 + remaining
        };

        for guess in candidates(words, &actual, valid, options.shortlist) {
            if guesses.contains(&guess) { continue; }
            consider(guess, score(guess));
        }

        // Always include the standard guess, even if the estimate left it off the shortlist.
        before = match standard {
            Some(guess) => {
                let turns = score(guess);
                consider(guess, turns);
                turns
            },
            None => rank::random_turns_for(words, &actual, &mut cache),
        };
    }

    Improvement {
        situation,
        answers: answers.len(),
        words: words.len(),
        before,
        guess: best[0].0.2,
        after: best[0].1,
        choices: best.iter().map(|(rank, _)| rank.2).collect(),
    }
}

/// For large clusters, optionally shortlist by the number of matching words left
/// per answer on a logarithmic scale. Always compute reported turns exactly.
fn candidates(words: &Vec<Word>, answers: &HashSet<Word>, valid: &Vec<Word>, shortlist: usize) -> Vec<Word> {
    if answers.len() == 1 { return answers.iter().copied().collect(); }
    if shortlist == 0 || shortlist >= valid.len() { return valid.clone(); }

    let mut ranked = Vec::new();
    let mut counts = [0usize; crate::response::ALL_GREEN as usize + 1];
    let mut responses = Vec::new();

    // Check membership once per word instead of once per guess.
    let is_answer: Vec<bool> = words.iter().map(|w| answers.contains(w)).collect();

    for guess in valid {
        counts.fill(0);
        responses.clear();

        // Count every matching word, but record one response per unsolved answer.
        for (word, actual) in words.iter().zip(&is_answer) {
            if guess == word { continue; }

            let response = Response::score(*guess, *word).value as usize;
            counts[response] += 1;
            if *actual { responses.push(response); }
        }

        // Estimate one turn for a single remaining word and another turn for each fourfold increase.
        let estimate = responses.iter().map(|r| 1.0 + (counts[*r] as f64).log2() / 2.0).sum::<f64>();
        ranked.push((estimate, *guess));
    }

    ranked.sort_by(|l, r| l.0.total_cmp(&r.0).then_with(|| l.1.cmp(&r.1)));
    ranked.into_iter().take(shortlist).map(|(_, guess)| guess).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{w, wv};

    #[test]
    fn specific_probe_and_followup() {
        let answers = wv("digit, fight, might, tight, wight");
        let words = wv("bight, dight, digit, dixit, fight, fixit, hight, immit, kight, might, pight, pipit, qubit, tight, wight, zizit");
        let mut valid = words.clone();
        valid.extend(wv("clint, soare, tumid, timid, fowth"));
        let guesses = wv("clint, soare");

        // TIMID distinguishes the answers better than guessing a matching word.
        let choice = best_change(&answers, &words, &valid, &guesses, None, &budget::Options { shortlist: 0, ..budget::Options::new(&words) }, 1);
        assert_eq!(choice.guess, w("timid"));
        assert!((choice.before - 22.880208333333332).abs() < 1e-9);
        assert_eq!(choice.after, 15.5);
        assert_eq!(choice.situation, "..i.T .....");

        // The fourth guess depends on the response to TIMID.
        // Find the same changes for any number of threads.
        let mut options = budget::Options { depth: Some(4), shortlist: 0, threads: 1, ..budget::Options::new(&valid) };
        let result = improve(&guesses, &answers, &valid, 3.0, &options);
        options.threads = 3;
        assert_eq!(improve(&guesses, &answers, &valid, 3.0, &options), result);

        assert!(result.contains("7.38    5    16   4.58 ->  3.10  timid"));
        assert!(result.contains("fowth  ..i.T ..... (timid) tI..."));

        // Limit the depth and raise the minimum savings. The difficulty report is independent.
        options.depth = Some(3);
        let result = improve(&guesses, &answers, &valid, 10.0, &options);
        assert!(!result.contains("Add guess 4"));
        assert!(!result.split("Hardest").next().unwrap().contains("timid  ..i.T ....."));
    }

    #[test]
    fn replacement_and_early_wins() {
        let answers = wv("clint, crust");
        let valid = wv("clint, soare, covet, curst, crust");

        // CLINT wins immediately. Only the CRUST game can benefit from a second guess.
        let result = improve(&wv("clint, soare"), &answers, &valid, 0.0, &budget::Options { shortlist: 0, ..budget::Options::new(&valid) });
        assert!(result.contains("1.50    1     3   2.50 ->  1.00  crust  C...T"));

        // SOARE leaves two words, so guess one of them without a rule.
        assert!(!result.contains("C...T s..r."));
        assert!(!result.contains("CLINT"));

        let result = improve(&wv("clint, crust"), &answers, &valid, 0.0, &budget::Options { shortlist: 0, ..budget::Options::new(&answers) });
        assert!(!result.contains("C...T"));
    }

    #[test]
    fn break_ties_by_new_letters_then_word() {
        let words = wv("civic, civil");
        let options = budget::Options { shortlist: 0, ..budget::Options::new(&words) };

        // CIVIL finds L in one answer. The extra C in CIVIC finds no new letters.
        let choice = best_change(&words, &words, &words, &wv("caper"), None, &options, 1);
        assert_eq!(choice.guess, w("civil"));

        // After CLAMP the L is already known, so CIVIC wins alphabetically.
        let choice = best_change(&words, &words, &words, &wv("clamp"), None, &options, 1);
        assert_eq!(choice.guess, w("civic"));
    }

    #[test]
    fn trade_turns_for_letters() {
        let words = wv("digit, fight, might, tight, wight");
        let valid = wv("digit, fight, might, tight, wight, tumid, fowth");
        let mut options = budget::Options { shortlist: 0, ..budget::Options::new(&words) };

        // TUMID splits these best. FIGHT costs more turns, but finds more letters.
        let choice = best_change(&words, &words, &valid, &Vec::new(), None, &options, 3);
        assert_eq!(choice.guess, w("tumid"));
        assert_eq!(choice.choices.len(), 3);

        options.letter_value = 0.5;
        let choice = best_change(&words, &words, &valid, &Vec::new(), None, &options, 1);
        assert_eq!(choice.guess, w("fight"));
    }

    #[test]
    fn large_replacement() {
        let answers = wv("aaaaa, bbbbb");
        let mut valid = answers.clone();

        // Add enough non-answers to force the large cluster path.
        for first in 'c'..='r' {
            for second in 'c'..='r' {
                valid.push(w(&format!("bbb{first}{second}")));
            }
        }

        let choice = best_change(&answers, &valid, &valid, &Vec::new(), Some(w("abbbb")), &budget::Options { shortlist: 1, ..budget::Options::new(&valid) }, 1);
        assert_eq!(choice.guess, w("bbbbb"));
        assert_eq!(choice.after, 3.0);
        assert_eq!(choice.before, 4.0);
    }
}
