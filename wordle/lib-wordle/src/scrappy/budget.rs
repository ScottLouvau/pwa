//! Allocate a limited number of exceptions across disjoint response branches.
//! Compare the default, the supplied strategy's play, and the best few changes
//! from improve. The budget allocation is exact over those choices.

use super::{best_change, children, parallel};
use crate::{rank::{self, Score}, response::Response, word::Word,
    wordle_tree::{WordleGuess, WordleTree, WordleTreeIdentifier, WordleTreeToStringOptions}};
use std::{collections::{HashMap, HashSet}, thread};
use WordleGuess::{Random, Specific};
use WordleTreeIdentifier::{Any, Response as On};

// ---- Compare openings under the same rule budget ----

// Strategy and Finalists take the text of a strategy file or the output of 'search'.
pub enum Input {
    Opening(Vec<Word>),
    Strategy(String),
    Finalists(String),
}

pub struct Options<'a> {
    pub words: &'a Vec<Word>,      // Words to guess randomly. Must include every answer.
    pub mode: &'a str,             // Name of the random play style for the report.
    pub budget: usize,             // Maximum total exceptions, including any kept from the input tree.
    pub depth: Option<usize>,      // Last turn on which to look for a new exception.
    pub shortlist: usize,          // Guesses to score in large clusters. Zero tries them all.
    pub choices: usize,            // Replacements to try for the last standard guess in each situation.
    pub letter_value: f64,         // Turns to give up for each new letter found.
    pub threads: usize,
}

impl Options<'_> {
    pub fn new(words: &Vec<Word>) -> Options<'_> {
        Options {
            words,
            mode: "random-valid",
            budget: 100,
            depth: None,
            shortlist: 100,
            choices: 10,
            letter_value: 0.0,
            threads: thread::available_parallelism().map_or(1, |n| n.get()),
        }
    }
}

pub struct ResultPlan {
    pub score: Score,              // Turns and letters found by the selected strategy.
    pub report: String,            // Changes to make and savings at smaller budgets.
    pub strategy: String,          // Tree in the format used by 'assess' and 'simulate'.
}

/// Optimize each opening and return the results best first. Report progress before
/// evaluating each opening so callers can show which one is being considered.
pub fn compare(input: Input, answers: &Vec<Word>, valid: &Vec<Word>, options: &Options,
    mut progress: impl FnMut(&[Word], usize)) -> Result<Vec<(Vec<Word>, ResultPlan)>, String> {

    // Only a strategy file supplies existing exceptions to consider keeping.
    let mut openings = Vec::new();
    match input {
        Input::Opening(guesses) => openings.push((guesses, None)),
        Input::Strategy(text) => {
            if text.trim().is_empty() { return Err("Empty strategy.".into()); }

            let tree = WordleTree::parse(text.lines())?;
            openings.push((opening(&tree), Some(tree)));
        },
        Input::Finalists(text) => {
            // Each search result has the guesses in the first brackets and a cluster vector in the second.
            for line in text.lines() {
                if line.trim().is_empty() || line.starts_with("Top ") { continue; }

                let (_, rest) = line.split_once('[').ok_or_else(|| format!("Expected search output: {line}"))?;
                let (words, _) = rest.split_once(']').ok_or_else(|| format!("Expected search output: {line}"))?;
                openings.push((crate::wv_safe(words)?, None));
            }
        },
    }

    if openings.is_empty() { return Err("No openings to compare.".into()); }

    // By default, look for up to two more guesses after the standard opening.
    let mut results = Vec::new();
    for (guesses, tree) in openings {
        if guesses.is_empty() || guesses.iter().any(|w| !valid.contains(w)) {
            return Err(format!("Expected a valid fixed opening, got {guesses:?}."));
        }

        let depth = options.depth.unwrap_or(guesses.len() + 2);
        if depth < guesses.len() || depth > guesses.len() + 2 {
            return Err("Use --depth from the opening length through two more turns.".into());
        }

        progress(&guesses, depth);
        let plan = optimize(&guesses, tree, answers, valid, depth, options)?;
        results.push((guesses, plan));
    }

    // Rank by turns after applying exceptions, less any credit for letters. Break ties by letters found, then alphabetically.
    let cost = |score: &Score| score.turns - options.letter_value * score.letters_found as f64;
    results.sort_by(|(a, l), (b, r)| cost(&l.score).total_cmp(&cost(&r.score))
        .then_with(|| r.score.letters_found.cmp(&l.score.letters_found))
        .then_with(|| a.cmp(b)));

    Ok(results)
}

// ---- Allocate rules across response clusters ----

// Each step identifies both the guess played and the response received.
type Path = Vec<(Word, Response)>;

#[derive(Clone)]
struct Rule {
    path: Path,                    // All guesses and responses leading to this situation.
    guess: WordleGuess,            // Specific guess to play, or Random to skip a standard.
}

#[derive(Clone, Default)]
struct Plan {
    turns: f64,                    // Total remaining turns across all answers in this branch.
    cost: f64,                     // Turns less the credit for letters found.
    letters: usize,                // New letters found before switching to random play.
    rules: Vec<Rule>,              // Rules in play order, with parents before their follow-ups.
}

impl Plan {
    fn better_than(&self, other: &Plan) -> bool {
        if (self.cost - other.cost).abs() > 1e-8 { return self.cost < other.cost; }
        if self.letters != other.letters { return self.letters > other.letters; }

        // Don't memorize another rule if it doesn't save turns or find more letters.
        self.rules.len() < other.rules.len()
    }

    fn add(&mut self, other: &Plan) {
        self.turns += other.turns;
        self.cost += other.cost;
        self.letters += other.letters;
        self.rules.extend_from_slice(&other.rules);
    }
}

// Keep only plans that improve on every smaller budget. At a given cost we
// need just one winner, since sibling situations have no shared answers.
fn prune(mut plans: Vec<Plan>) -> Vec<Plan> {
    plans.sort_by_key(|p| p.rules.len());

    let mut best: Vec<Plan> = Vec::new();
    for plan in plans {
        if let Some(last) = best.last() {
            if !plan.better_than(last) { continue; }

            // Replace the previous winner if both used the same number of rules.
            if plan.rules.len() == last.rules.len() { best.pop(); }
        }

        best.push(plan);
    }

    best
}

fn combine(mut left: Vec<Plan>, right: Vec<Plan>, budget: usize) -> Vec<Plan> {
    // Usually there is no useful exception for this response. Just add its turns and letters.
    if right.len() == 1 && right[0].rules.is_empty() {
        for plan in &mut left { plan.add(&right[0]); }
        return left;
    }

    // Try each way of dividing the budget between this response and the ones already scored.
    // Both lists are in order by rule count, so stop at the first combination over budget.
    let mut choices = Vec::new();
    for first in left {
        for second in &right {
            if first.rules.len() + second.rules.len() > budget { break; }

            let mut plan = first.clone();
            plan.add(second);
            choices.push(plan);
        }
    }

    prune(choices)
}

fn planned(guess: Word, answers: &[Word], path: &Path, letter_value: f64) -> Plan {
    // Only credit letters which haven't already been revealed by an earlier guess.
    let mut letters = guess.letters_in_word();
    for (previous, _) in path {
        letters &= !previous.letters_in_word();
    }

    let found: usize = answers.iter().map(|w| (letters & w.letters_in_word()).count_ones() as usize).sum();

    // Each remaining answer costs one turn for this guess, including the answer it solves.
    Plan {
        turns: answers.len() as f64,
        cost: answers.len() as f64 - letter_value * found as f64,
        letters: found,
        rules: Vec::new(),
    }
}

struct Optimizer<'a> {
    valid: &'a Vec<Word>,          // All possible planned guesses, including probes.
    actual: HashSet<Word>,         // Only these words contribute turns when scoring a cluster.
    opening: &'a [Word],           // Standard guesses, before applying any exceptions.
    depth: usize,
    options: &'a Options<'a>,
}

impl Optimizer<'_> {
    fn random(&self, words: &Vec<Word>) -> Plan {
        // Random play uses no more rules and earns no more credit for letters found.
        let turns = rank::random_turns_for(words, &self.actual, &mut HashMap::new());
        Plan { turns, cost: turns, ..Plan::default() }
    }

    // Score the actual tree, independent of stored estimates. Recompute node
    // statistics so the exported strategy can be read by assess and simulate.
    fn replay(&self, tree: &mut WordleTree, answers: &Vec<Word>, words: &Vec<Word>, path: &mut Path) -> Plan {
        let mut result = match tree.next_guess {
            Random => self.random(words),
            Specific(guess) => {
                let mut result = planned(guess, answers, path, self.options.letter_value);

                // Match tree rules using the actual answers. Carry all matching words
                // along separately for when the strategy switches to random guessing.
                for (child, matching) in children(answers, words, guess) {
                    // A missing child plays randomly, just like an explicit '*' rule.
                    let mut fallback = WordleTree::new_sentinel();
                    let next = match tree.matching_child(&child) {
                        Some(i) => &mut tree.subtree.as_mut().unwrap()[i],
                        None => &mut fallback,
                    };

                    path.push((guess, Response::score(guess, child[0])));
                    let branch = self.replay(next, &child, &matching, path);
                    result.add(&branch);
                    path.pop();
                }

                result
            }
        };

        // Count a skip if the opening still called for another specific guess.
        if tree.next_guess != self.default_guess(path) {
            result.rules.push(Rule { path: path.clone(), guess: tree.next_guess });
        }

        // A wildcard node may be used by several clusters. Include the guesses leading to it.
        tree.answer_count += answers.len();
        tree.outer_total_turns += result.turns + (answers.len() * path.len()) as f64;

        result
    }

    fn default_guess(&self, path: &[(Word, Response)]) -> WordleGuess {
        // After deviating from the opening, play randomly unless another rule applies.
        for ((guess, _), standard) in path.iter().zip(self.opening) {
            if guess != standard { return Random; }
        }

        self.opening.get(path.len()).copied().map_or(Random, Specific)
    }

    fn plans(&self, tree: Option<&WordleTree>, answers: &Vec<Word>, words: &Vec<Word>, path: &Path, budget: usize) -> Vec<Plan> {
        let standard = self.default_guess(path);
        let mut choices = vec![standard];

        // Always consider the standard. If we can spend a rule, also try keeping
        // the current strategy's guess and playing the best few changes.
        if budget > 0 && !path.is_empty() {
            if let Some(existing) = tree.map(|t| t.next_guess) {
                if existing != standard { choices.push(existing); }
            }

            // Keep the prefix fixed. Try a replacement for the last standard
            // and a specific play wherever random guessing would otherwise start.
            if path.len() < self.depth && path.len() + 1 >= self.opening.len() && (words.len() > 1 || standard != Random) {
                let guesses = path.iter().map(|(word, _)| *word).collect();
                let next = match standard {
                    Specific(word) => Some(word),
                    Random => None,
                };

                // A runner-up can win once it has its own follow-ups. This rarely helps on later turns.
                let count = if standard == Random { 1 } else { self.options.choices };
                let change = best_change(answers, words, self.valid, &guesses, next, self.options, count);

                for word in &change.choices {
                    let guess = Specific(*word);
                    if !choices.contains(&guess) && (standard != Random || change.saved() > 1e-9) {
                        choices.push(guess);
                    }
                }
            }
        }

        // For each guess, find the best continuation at each affordable rule count.
        let mut alternatives = Vec::new();
        for guess in choices {
            let mut base = match guess {
                Random => self.random(words),
                Specific(word) => planned(word, answers, path, self.options.letter_value),
            };

            // Reserve the rule for this guess before distributing the rest to its children.
            let cost = usize::from(guess != standard);
            if cost > 0 {
                base.rules.push(Rule { path: path.clone(), guess });
            }

            let mut plans = vec![base];
            if let Specific(word) = guess {
                // Each response to the first guess is independent, so score those in parallel.
                let threads = if path.is_empty() { self.options.threads } else { 1 };
                let branches = parallel(&children(answers, words, word), threads, |(_, m)| m.len(), |(child, matching)| {
                    // Follow the old subtree only if we played the same guess.
                    // Otherwise the old responses no longer describe these clusters.
                    let fallback = WordleTree::new_sentinel();
                    let next = tree.filter(|t| t.next_guess == guess).map(|t| {
                        match t.matching_child(child) {
                            Some(i) => &t.subtree.as_ref().unwrap()[i],
                            None => &fallback,
                        }
                    });

                    let mut path = path.clone();
                    path.push((word, Response::score(word, child[0])));

                    self.plans(next, child, matching, &path, budget - cost)
                });

                // Combine each response with the ones already considered for this guess.
                for options in branches {
                    plans = combine(plans, options, budget);
                }
            }

            alternatives.extend(plans);
        }

        // Different guesses for this situation are alternatives. Keep the best for each budget.
        prune(alternatives)
    }
}

// ---- Convert between a list of exceptions and a WordleTree ----

fn standards(opening: &[Word]) -> WordleTree {
    // A wildcard child applies to every response without a more specific rule.
    let mut tree = WordleTree::new(Any, Specific(opening[0]));

    if opening.len() > 1 {
        tree.add_child_without_rollup(standards(&opening[1..]));
    }

    tree
}

// Emit only the paths needed to express the rules. A repeated standard
// guess used to route to a later exception doesn't spend another rule.
fn build(opening: &[Word], rules: &[Rule]) -> WordleTree {
    let mut root = standards(opening);

    // Follow the part of the path already in the tree. Add nodes for any new responses.
    for rule in rules {
        let mut node = &mut root;
        for (i, &(guess, response)) in rule.path.iter().enumerate() {
            let id = On(guess, response);
            let children = node.subtree.get_or_insert_with(Vec::new);

            let index = children.iter().position(|c| c.identifier == id).unwrap_or_else(|| {
                let mut child = if i + 1 == rule.path.len() {
                    WordleTree::new(id, rule.guess)
                } else {
                    // An earlier deviation, if any, was inserted before its descendants.
                    standards(&opening[i+1..])
                };

                child.identifier = id;
                children.push(child);
                children.len() - 1
            });

            node = &mut children[index];
        }
    }

    root
}

/// Follow the wildcard children to recover the standard guesses from a strategy.
pub fn opening(tree: &WordleTree) -> Vec<Word> {
    let mut result = Vec::new();
    let mut node = tree;

    while let Specific(word) = node.next_guess {
        result.push(word);

        let Some(child) = node.subtree.iter().flatten().find(|c| c.identifier == Any) else { break; };
        node = child;
    }

    result
}

/// Choose exceptions for one opening. If given a strategy, compare against its actual play.
pub fn optimize(guesses: &[Word], mut tree: Option<WordleTree>, answers: &Vec<Word>, valid: &Vec<Word>,
    depth: usize, options: &Options) -> Result<ResultPlan, String> {
    if guesses.is_empty() { return Err("Expected a fixed first guess.".into()); }

    // Only the random guess pool changes between modes. Score the same answers in both.
    let words = options.words;
    let optimizer = Optimizer {
        valid,
        actual: answers.iter().copied().collect(),
        opening: guesses,
        depth,
        options,
    };

    // Score the input with the same word lists and scoring mode as the proposed changes.
    let mut path = Vec::new();
    let original = tree.as_mut().map(|t| optimizer.replay(t, answers, words, &mut path));

    // The first plan uses no rules. Each subsequent plan improves on all cheaper plans.
    let plans = optimizer.plans(tree.as_ref(), answers, words, &path, options.budget);
    let best = plans.last().unwrap();

    // Replay the new tree to fill in its counts and check that it plays the selected rules.
    let mut output = build(guesses, &best.rules);
    let replay = optimizer.replay(&mut output, answers, words, &mut path);

    if (best.turns - replay.turns).abs() > 1e-6 || best.letters != replay.letters || best.rules.len() != replay.rules.len() {
        return Err("Optimized strategy failed replay.".into());
    }

    // Always include the response for an explicit skip, even for a single answer.
    let mut strategy = String::new();
    let format = WordleTreeToStringOptions {
        always_show_identifiers: true,
        ..WordleTreeToStringOptions::default()
    };

    output.add_to_string(&format, 0, &mut strategy);

    let report = report(&optimizer, &plans, original.as_ref(), answers.len(), options.budget);
    let score = Score {
        turns: best.turns,
        letters_found: best.letters,
    };

    Ok(ResultPlan { score, report, strategy })
}

// ---- Show the improvement and the changes needed to play it ----

fn describe(plan: &Plan, count: usize) -> String {
    format!("{:.2} turns ({:.5} avg), {} letters, {} rules", plan.turns, plan.turns / count as f64, plan.letters, plan.rules.len())
}

fn action(guess: WordleGuess) -> String {
    match guess {
        Random => "*".into(),
        Specific(word) => word.to_string(),
    }
}

fn report(optimizer: &Optimizer, plans: &[Plan], original: Option<&Plan>, count: usize, budget: usize) -> String {
    let guesses = optimizer.opening;
    let best = plans.last().unwrap();
    let baseline = original.unwrap_or(&plans[0]);

    // Compare the standard opening, the supplied strategy (if any) and the winner.
    let mut report = format!("Opening {guesses:?}  {}\n", describe(&plans[0], count));
    if let Some(input) = original {
        report += &format!("Input strategy  {}\n", describe(input, count));
    }

    let saved = baseline.turns - best.turns;
    let direction = if saved >= 0.0 { "saved" } else { "added" };
    report += &format!("Budget {budget}  {}  ({:.2} turns {direction})\n", describe(best, count), saved.abs());

    // Show how much of the improvement we can get with fewer rules.
    for limit in [10, 25, 50, 75, 100] {
        if limit >= best.rules.len() { break; }

        let plan = plans.iter().rev().find(|p| p.rules.len() <= limit).unwrap();
        report += &format!("  Up to {limit:3} rules  {}\n", describe(plan, count));
    }

    // List new and changed rules, then any old rules that can be dropped.
    report += "\nChanges from input (* means random, replacing a guess drops its old follow-ups)\n";
    for rule in &best.rules {
        let old = baseline.rules.iter().find(|r| r.path == rule.path)
            .map_or_else(|| optimizer.default_guess(&rule.path), |r| r.guess);

        if old != rule.guess {
            report += &change(rule, old, rule.guess);
        }
    }

    // When an earlier guess changed, its old follow-ups are already gone.
    // Only report rules to drop in situations the new strategy still reaches.
    for rule in &baseline.rules {
        if best.rules.iter().any(|r| r.path == rule.path) { continue; }
        if !follows(&rule.path, optimizer, &best.rules) { continue; }

        report += &change(rule, rule.guess, optimizer.default_guess(&rule.path));
    }

    report
}

fn follows(path: &Path, optimizer: &Optimizer, rules: &[Rule]) -> bool {
    for (i, (guess, _)) in path.iter().enumerate() {
        // Look up the exception for the responses before this turn, or use the standard guess.
        let expected = rules.iter().find(|r| r.path == path[..i]).map(|r| r.guess)
            .unwrap_or_else(|| optimizer.default_guess(&path[..i]));

        if expected != Specific(*guess) { return false; }
    }

    true
}

fn change(rule: &Rule, old: WordleGuess, new: WordleGuess) -> String {
    // Show each response beside the guess that produced it so a later rule can be played by hand.
    let mut line = String::new();
    for (word, response) in &rule.path {
        line += &format!("{} {}  ", word, response.to_knowns_string(word));
    }

    format!("{line}{} -> {}\n", action(old), action(new))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{w, wv, rank::Scoring, wordle_tree::tree_player::TreePlayer};
    use std::path::Path as FilePath;

    #[test]
    fn compare_finalists() {
        let answers = wv("crust");
        let valid = wv("clint, soare, crust, curst");
        let options = Options { budget: 0, ..Options::new(&valid) };

        // Read guesses from search output, ignoring the previous scores and cluster vectors.
        let text = "Top 2 (best first):\n1 turns: [clint, soare] [1]\n2 turns: [crust] []";

        let mut evaluated = Vec::new();
        let results = compare(Input::Finalists(text.into()), &answers, &valid, &options, |guesses, depth| {
            evaluated.push((guesses.to_vec(), depth));
        }).unwrap();

        // Use the default depth for each opening, even if their lengths differ.
        assert_eq!(evaluated, vec![(wv("clint, soare"), 4), (wv("crust"), 3)]);

        // The second opening wins immediately. CLINT SOARE still leaves CRUST and CURST.
        assert_eq!(results[0].0, wv("crust"));
        assert_eq!(results[0].1.score.turns, 1.0);
        assert_eq!(results[1].1.score.turns, 3.5);
    }

    #[test]
    fn invalid_budget_inputs() {
        let answers = wv("crust");
        let options = Options { budget: 1, depth: Some(4), ..Options::new(&answers) };

        // Don't start scoring an empty file, a malformed result, an unknown word or an invalid depth.
        let inputs = [
            Input::Strategy(String::new()),
            Input::Finalists("Top 0".into()),
            Input::Finalists("missing brackets".into()),
            Input::Opening(wv("curst")),
            Input::Opening(wv("crust")),
        ];

        for input in inputs {
            assert!(compare(input, &answers, &answers, &options, |_, _| panic!()).is_err());
        }
    }

    #[test]
    fn allocate_across_branches() {
        let plan = |turns, letters, rules| Plan {
            turns, cost: turns, letters, rules: vec![Rule { path: Vec::new(), guess: Random }; rules],
        };

        // Spending both rules in one branch beats taking the two best single changes.
        let left = vec![plan(20.0, 0, 0), plan(18.0, 2, 1), plan(8.0, 3, 2)];
        let right = vec![plan(10.0, 0, 0), plan(4.0, 2, 1)];

        let plans = combine(left, right, 2);
        assert_eq!(plans.iter().map(|p| p.turns).collect::<Vec<_>>(), vec![30.0, 24.0, 18.0]);

        // For equal turns, prefer more letters and then fewer rules.
        let ties = prune(vec![plan(5.0, 2, 1), plan(5.0, 4, 1), plan(5.0, 4, 2)]);
        assert_eq!(ties.len(), 1);
        assert_eq!(ties[0].letters, 4);
        assert_eq!(ties[0].rules.len(), 1);
    }

    #[test]
    fn replacement_removes_obsolete_followups() {
        let guesses = wv("clint, soare");
        let answers = wv("crust");
        let valid = wv("clint, soare, crust, curst");
        let input = "(*, 1) -> clint\n    (*, 1) -> soare\n        (> s..r., 1) -> curst";

        // With one exception, play CRUST instead of SOARE and drop the CURST follow-up.
        for (budget, expected) in [(0, 3.5), (1, 2.0)] {
            let tree = WordleTree::parse(input.lines()).unwrap();
            let result = optimize(&guesses, Some(tree), &answers, &valid, 4, &Options { budget, shortlist: 0, ..Options::new(&valid) }).unwrap();

            assert_eq!(result.score.turns, expected);
            assert!(result.report.contains("Input strategy  4.00 turns"));
            assert!(!result.strategy.contains("curst"));

            // Verify that TreePlayer makes the same choices after reloading the exported tree.
            let saved = WordleTree::parse(result.strategy.lines()).unwrap();
            let mut player = TreePlayer::new(&saved);
            assert_eq!(player.choose(&Vec::new(), 1, &answers), Some(w("clint")));

            let second = if budget == 0 { w("soare") } else { w("crust") };
            assert_eq!(player.choose(&wv("clint"), 2, &answers), Some(second));
        }
    }

    #[test]
    fn followups_share_standard_without_charging_for_it() {
        let guesses = wv("clint, soare");
        let answers = wv("digit, fight, might, tight, wight");
        let valid = wv("clint, soare, bight, dight, digit, dixit, fight, fixit, hight, immit, kight, might, pight, pipit, qubit, tight, wight, zizit, timid, tumid, fowth");

        // Playing TIMID and then FOWTH costs two rules. Repeating SOARE in the
        // tree to identify the response to CLINT doesn't cost a third.
        let mut path = vec![(w("clint"), crate::r("bbybg")), (w("soare"), crate::r("bbbbb"))];
        let first = Rule { path: path.clone(), guess: Specific(w("timid")) };

        path.push((w("timid"), Response::score(w("timid"), w("fight"))));
        let second = Rule { path, guess: Specific(w("fowth")) };

        let mut tree = build(&guesses, &[first, second]);
        let options = Options::new(&valid);
        let optimizer = Optimizer {
            valid: &valid,
            actual: answers.iter().copied().collect(),
            opening: &guesses,
            depth: 4,
            options: &options,
        };

        // Check the combined cost of the opening and both exceptions.
        let result = optimizer.replay(&mut tree, &answers, &valid, &mut Vec::new());
        assert_eq!(result.rules.len(), 2);
        assert_eq!(result.turns, 22.5);
    }

    #[test]
    fn v13_baseline() {
        let mut answers = Word::parse_file(FilePath::new("../data/2315/answers.txt"));
        answers.sort();
        let valid = Word::parse_file(FilePath::new("../data/2315/valid.txt"));

        // Read and score v13, then see what remains with no exceptions.
        let input = include_str!("../../../data/v13.txt");
        let options = Options { budget: 0, depth: Some(4), ..Options::new(&valid) };
        let results = compare(Input::Strategy(input.into()), &answers, &valid, &options, |_, _| {}).unwrap();
        let (guesses, result) = &results[0];

        assert_eq!(*guesses, wv("clint, soare"));
        assert!(result.report.contains("Input strategy  9759.42 turns (4.21573 avg), 7240 letters, 102 rules"));

        // Without exceptions, the cost should match 'score random-valid CLINT SOARE'.
        let fixed = rank::score_opening(&answers, &valid, guesses, Scoring::RandomValid);
        assert!((fixed.turns - result.score.turns).abs() < 1e-7);
        assert_eq!(fixed.letters_found, result.score.letters_found);
    }
}
