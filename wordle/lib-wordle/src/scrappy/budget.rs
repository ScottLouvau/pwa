//! Allocate a limited number of exceptions across disjoint response branches.
//! Compare the default, the supplied strategy's play, and the best few changes
//! from improve. The budget allocation is exact over those choices.

use super::{best_change, children, parallel};
use crate::{rank::{self, Score}, response::Response, table, word::Word,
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
    pub word_cost: f64,            // Turns to give up for each word which no longer needs to be learned.
    pub threads: usize,
}

impl Options<'_> {
    pub fn new(words: &Vec<Word>) -> Options<'_> {
        Options {
            words,
            mode: "random-normal",
            budget: 100,
            depth: None,
            shortlist: 100,
            choices: 10,
            letter_value: 0.0,
            word_cost: 0.0,
            threads: thread::available_parallelism().map_or(1, |n| n.get()),
        }
    }
}

pub struct ResultPlan {
    pub score: Score,              // Turns and letters found by the selected strategy.
    pub words: usize,              // Different words to learn, besides the opening.
    pub clusters: usize,           // Groups of answers left after the planned guesses.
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
            for line in text.lines() {
                if line.trim().is_empty() || line.starts_with("Top ") { continue; }

                // Each search result is a table row starting with the guesses.
                if line.trim_start().starts_with('|') {
                    if let Some(words) = table::parse_opening(line) {
                        openings.push((crate::wv_safe(&words.split_whitespace().collect::<Vec<_>>().join(","))?, None));
                    }

                    continue;
                }

                // Older results have the guesses in the first brackets and a cluster vector in the second.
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

    // Rank by turns after applying exceptions, less any credit for letters and plus any cost for words. Break ties by letters found, then alphabetically.
    let cost = |plan: &ResultPlan| plan.score.turns - options.letter_value * plan.score.letters_found as f64 + options.word_cost * plan.words as f64;
    results.sort_by(|(a, l), (b, r)| cost(l).total_cmp(&cost(r))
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
    clusters: usize,               // Groups of answers left when switching to random play.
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
        self.clusters += other.clusters;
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
        clusters: 0,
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
        Plan { turns, cost: turns, clusters: 1, ..Plan::default() }
    }

    // Guess one of the last words early. Still count the clusters the standards would leave to match 'search'.
    fn guess_early(&self, answers: &Vec<Word>, words: &Vec<Word>, path: &Path) -> Plan {
        let mut path = path.clone();
        let mut clusters = vec![answers.clone()];
        while let Specific(guess) = self.default_guess(&path) {
            clusters = clusters.iter().flat_map(|c| children(c, c, guess)).map(|(answers, _)| answers).collect();
            path.push((guess, Response::new(0)));
        }

        Plan { clusters: clusters.len(), ..self.random(words) }
    }

    // Score the actual tree, independent of stored estimates. Recompute node
    // statistics so the exported strategy can be read by assess and simulate.
    fn replay(&self, tree: &mut WordleTree, answers: &Vec<Word>, words: &Vec<Word>, path: &mut Path) -> Plan {
        // With one or two words left, guess one instead of playing the tree. This doesn't cost a rule.
        let guess_now = !path.is_empty() && rank::guess_now(words);

        let mut result = match tree.next_guess {
            _ if guess_now => self.guess_early(answers, words, path),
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
        if !guess_now && tree.next_guess != self.default_guess(path) {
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
        if !path.is_empty() && rank::guess_now(words) { return vec![self.guess_early(answers, words, path)]; }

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
            if path.len() < self.depth && path.len() + 1 >= self.opening.len() {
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

// ---- Reuse words ----

/// Find each different word to learn and the rules which use it, most used first.
fn words_to_learn<'a>(opening: &[Word], rules: &'a [Rule]) -> Vec<(Word, Vec<&'a Rule>)> {
    let mut result: Vec<(Word, Vec<&Rule>)> = Vec::new();
    for rule in rules {
        let Specific(word) = rule.guess else { continue; };
        if opening.contains(&word) { continue; }

        match result.iter_mut().find(|(w, _)| *w == word) {
            Some((_, uses)) => uses.push(rule),
            None => result.push((word, vec![rule])),
        }
    }

    result.sort_by(|l, r| r.1.len().cmp(&l.1.len()).then_with(|| l.0.cmp(&r.0)));
    result
}

impl Optimizer<'_> {
    /// Score a list of rules from one situation on.
    fn play(&self, rules: &[Rule], answers: &Vec<Word>, words: &Vec<Word>, path: &mut Path) -> Plan {
        if !path.is_empty() && rank::guess_now(words) { return self.guess_early(answers, words, path); }

        let rule = rules.iter().find(|r| r.path == *path);
        let guess = rule.map_or_else(|| self.default_guess(path), |r| r.guess);
        let mut result = match guess {
            Random => self.random(words),
            Specific(word) => planned(word, answers, path, self.options.letter_value),
        };

        result.rules.extend(rule.cloned());

        if let Specific(word) = guess {
            for (child, matching) in children(answers, words, word) {
                path.push((word, Response::score(word, child[0])));
                result.add(&self.play(rules, &child, &matching, path));
                path.pop();
            }
        }

        result
    }

    /// Replace every use of a word with others already in the strategy, or drop those rules, when that costs little enough.
    /// This looks at one word at a time, since reusing words ties separate branches together.
    fn reuse_words(&self, plan: &Plan, answers: &Vec<Word>, words: &Vec<Word>) -> Plan {
        let mut rules = plan.rules.clone();
        let mut costs = HashMap::new();

        loop {
            let learned = words_to_learn(self.opening, &rules);
            let mut best = (1e-8, None);

            for (word, uses) in &learned {
                let known: Vec<Word> = learned.iter().map(|(w, _)| *w).chain(self.opening.iter().copied()).filter(|w| w != word).collect();
                let mut replaced = rules.clone();
                let mut added = 0.0;

                for rule in uses {
                    // An earlier replacement may have already dropped this follow-up.
                    if !replaced.iter().any(|r| r.path == rule.path) { continue; }

                    // Replacing a guess drops its follow-ups.
                    let branch: Vec<Rule> = replaced.extract_if(.., |r| r.path.starts_with(&rule.path)).collect();
                    let (turns, guess) = self.replace_word(rule, &branch, &known, answers, words, &mut costs);
                    added += turns;

                    if guess != self.default_guess(&rule.path) { replaced.push(Rule { path: rule.path.clone(), guess }); }
                }

                let fewer = learned.len() - words_to_learn(self.opening, &replaced).len();
                let saved = fewer as f64 * self.options.word_cost - added;
                if saved > best.0 { best = (saved, Some(replaced)); }
            }

            // Make the best change each time. It can make other words more or less useful.
            let Some(replaced) = best.1 else { break; };
            rules = replaced;
        }

        self.play(&rules, answers, words, &mut Vec::new())
    }

    /// Find the known word, or no rule, which costs the least in place of this one. Return the turns it adds.
    fn replace_word(&self, rule: &Rule, branch: &[Rule], known: &[Word], answers: &Vec<Word>, words: &Vec<Word>,
        costs: &mut HashMap<(Path, WordleGuess), f64>) -> (f64, WordleGuess) {
        let (answers, words) = (matching(&rule.path, answers), matching(&rule.path, words));

        let mut path = rule.path.clone();
        let before = self.play(branch, &answers, &words, &mut path).cost;

        let mut best = (f64::INFINITY, Random);
        for guess in std::iter::once(self.default_guess(&path)).chain(known.iter().copied().map(Specific)) {
            // The same words come up each time around, so only play each once per situation.
            let after = *costs.entry((path.clone(), guess)).or_insert_with(|| {
                self.play(&[Rule { path: path.clone(), guess }], &answers, &words, &mut path).cost
            });

            if after < best.0 - 1e-8 { best = (after, guess); }
        }

        (best.0 - before, best.1)
    }
}

/// Find the words left after these guesses and responses.
fn matching(path: &[(Word, Response)], words: &[Word]) -> Vec<Word> {
    words.iter().copied().filter(|w| path.iter().all(|(g, r)| g != w && Response::score(*g, *w) == *r)).collect()
}

// ---- Choose characteristic words ----

/// Choose an answer to memorize along with each rule. Use one of the best guesses from the largest
/// cluster left after the rule's guess. If there are several, prefer one like the other answers.
impl Optimizer<'_> {
    fn characteristic(&self, rule: &Rule, rules: &[Rule], answers: &Vec<Word>, words: &Vec<Word>) -> Option<Word> {
        let Specific(guess) = rule.guess else { return None; };
        let (answers, words) = (matching(&rule.path, answers), matching(&rule.path, words));

        // Skip clusters with a rule of their own. Those have their own word.
        let mut path = rule.path.clone();
        let mut clusters = children(&answers, &words, guess);
        clusters.retain(|(cluster, _)| {
            path.push((guess, Response::score(guess, cluster[0])));
            let has_rule = rules.iter().any(|r| r.path == path);
            path.pop();
            !has_rule
        });

        let size = clusters.iter().map(|(cluster, _)| cluster.len()).max()?;
        let mut choices = Vec::new();
        for (cluster, words) in clusters.iter().filter(|(cluster, _)| cluster.len() == size) {
            // Score guessing each answer next, and then playing randomly.
            let turns: Vec<f64> = cluster.iter().map(|word| {
                children(cluster, words, *word).iter().map(|(_, words)| self.random(words).turns).sum()
            }).collect();

            let best = turns.iter().copied().fold(f64::INFINITY, f64::min);
            choices.extend(cluster.iter().zip(&turns).filter(|(_, turns)| **turns < best + 1e-8).map(|(word, _)| *word));
        }

        // WHISK is like BRISK and FRISK. Break ties alphabetically.
        let alike = |word: Word| answers.iter().filter(|a| {
            **a != word && a.iter().zip(word.iter()).filter(|(l, r)| l == r).count() >= 3
        }).count();

        choices.into_iter().min_by_key(|word| (std::cmp::Reverse(alike(*word)), *word))
    }

    /// Keep the words in the input strategy wherever the new one still plays the same guess.
    fn characteristics(&self, input: Option<&WordleTree>, rules: &[Rule], answers: &Vec<Word>, words: &Vec<Word>) -> Vec<(Rule, Word)> {
        let mut existing = Vec::new();
        if let Some(tree) = input { self.existing_words(tree, answers, words, &mut Vec::new(), &mut existing); }

        let mut result = Vec::new();
        for rule in rules {
            let kept = existing.iter().find(|(r, _)| r.path == rule.path && r.guess == rule.guess).map(|(_, word)| *word);
            if let Some(word) = kept.or_else(|| self.characteristic(rule, rules, answers, words)) {
                result.push((rule.clone(), word));
            }
        }

        // A standard guess isn't a rule, but can still have a word to remember when to play it.
        for (rule, word) in existing {
            if rule.guess == self.default_guess(&rule.path) && !rules.iter().any(|r| r.path == rule.path) && follows(&rule.path, self, rules) {
                result.push((rule, word));
            }
        }

        result
    }

    fn existing_words(&self, tree: &WordleTree, answers: &Vec<Word>, words: &Vec<Word>, path: &mut Path, found: &mut Vec<(Rule, Word)>) {
        // Ignore a word which isn't possible after the guess.
        if let Some(word) = tree.characteristic.filter(|w| words.contains(w) && tree.next_guess != Specific(*w)) {
            // A wildcard applies to many situations, so there isn't a single rule for it.
            if tree.identifier.is_cluster() { found.push((Rule { path: path.clone(), guess: tree.next_guess }, word)); }
        }

        let Specific(guess) = tree.next_guess else { return; };
        for (child, matching) in children(answers, words, guess) {
            let Some(i) = tree.matching_child(&child) else { continue; };
            path.push((guess, Response::score(guess, child[0])));
            self.existing_words(&tree.subtree.as_ref().unwrap()[i], &child, &matching, path, found);
            path.pop();
        }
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
                let standard = rule.path[..=i].iter().map(|(word, _)| Specific(*word)).chain([rule.guess])
                    .eq(opening.iter().take(i + 2).map(|word| Specific(*word)));

                let mut child = if i + 1 == rule.path.len() && !standard {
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

/// Write a word on the line for a rule already in the tree.
fn set_characteristic(tree: &mut WordleTree, path: &[(Word, Response)], word: Word) {
    let Some((guess, response)) = path.first() else { tree.characteristic = Some(word); return; };

    let id = On(*guess, *response);
    if let Some(child) = tree.subtree.iter_mut().flatten().find(|c| c.identifier == id) {
        set_characteristic(child, &path[1..], word);
    }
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
    let mut plans = optimizer.plans(tree.as_ref(), answers, words, &path, options.budget);
    if options.word_cost > 0.0 {
        let plan = optimizer.reuse_words(plans.last().unwrap(), answers, words);
        plans.pop();
        plans.push(plan);
    }

    let best = plans.last().unwrap();

    // Replay the new tree to fill in its counts and check that it plays the selected rules.
    let characteristics = optimizer.characteristics(tree.as_ref(), &best.rules, answers, words);
    let mut lines = best.rules.clone();
    lines.extend(characteristics.iter().map(|(rule, _)| rule).filter(|r| !best.rules.iter().any(|b| b.path == r.path)).cloned());

    let mut output = build(guesses, &lines);
    for (rule, word) in &characteristics { set_characteristic(&mut output, &rule.path, *word); }
    let replay = optimizer.replay(&mut output, answers, words, &mut path);

    if (best.turns - replay.turns).abs() > 1e-6 || best.letters != replay.letters || best.rules.len() != replay.rules.len() || best.clusters != replay.clusters {
        return Err("Optimized strategy failed replay.".into());
    }

    // Always include the response for an explicit skip, even for a single answer.
    let mut strategy = String::new();
    let format = WordleTreeToStringOptions {
        always_show_identifiers: true,
        ..WordleTreeToStringOptions::default()
    };

    output.add_to_string(&format, 0, &mut strategy);

    let report = report(&optimizer, &plans, original.as_ref(), &characteristics, answers, words);
    let score = Score {
        turns: best.turns,
        letters_found: best.letters,
    };

    let words = words_to_learn(guesses, &best.rules).len();

    Ok(ResultPlan { score, words, clusters: best.clusters, report, strategy })
}

// ---- Show the improvement and the changes needed to play it ----

fn report(optimizer: &Optimizer, plans: &[Plan], original: Option<&Plan>, characteristics: &[(Rule, Word)],
    answers: &Vec<Word>, words: &Vec<Word>) -> String {
    let opening = optimizer.opening;
    let best = plans.last().unwrap();
    let baseline = original.unwrap_or(&plans[0]);

    // Show how much of the improvement we can get with fewer rules, down to the opening alone.
    let mut rows = vec![(best, false)];
    for limit in [100, 75, 50, 25, 10, 0] {
        let plan = plans.iter().rev().find(|p| p.rules.len() <= limit).unwrap();
        if plan.rules.len() < rows.last().unwrap().0.rules.len() { rows.push((plan, false)); }
    }

    // Put the supplied strategy (if any) beside the plans with about as many rules.
    if let Some(input) = original {
        let index = rows.partition_point(|(plan, _)| plan.rules.len() >= input.rules.len());
        rows.insert(index, (input, true));
    }

    // Reusing words is a goal only if they have a cost.
    let mut headers = vec!["Rules", "Turns", "Turn Avg", "Letters", "Clusters"];
    let show_words = optimizer.options.word_cost > 0.0;
    if show_words { headers.push("Words"); }

    let rows: Vec<Vec<String>> = rows.iter().map(|(plan, input)| {
        let mut row = vec![format!("{}{}", if *input { "input " } else { "" }, plan.rules.len())];
        row.extend(table::scores(plan.turns, answers.len(), plan.letters, plan.clusters));
        if show_words { row.push(table::count(words_to_learn(opening, &plan.rules).len())); }
        row
    }).collect();

    let mut report = format!("{} ({})\n\n{}", table::words(opening), optimizer.options.mode, table::write(&headers, &rows, false));
    report += "\nChanges from input (- saves turns, including any follow-ups below. * is a random guess)\n";

    // List new and changed rules, and any old rules that can be dropped.
    let mut changes = Vec::new();
    for rule in best.rules.iter().chain(&baseline.rules) {
        let rules = [&best.rules, &baseline.rules].map(|rules| rules.iter().find(|r| r.path == rule.path));
        let [new, old] = rules.map(|r| r.map_or_else(|| optimizer.default_guess(&rule.path), |r| r.guess));

        // When an earlier guess changed, its old follow-ups are already gone.
        // Only report situations the new strategy still reaches.
        if new == old || changes.iter().any(|(r, _): &(Rule, f64)| r.path == rule.path) { continue; }
        if !follows(&rule.path, optimizer, &best.rules) { continue; }

        // Compare all of the old and new play here. A follow-up to a new guess is compared to playing
        // randomly, so it shows how much of the savings for the new guess depend on learning it.
        let (left, matching) = (matching(&rule.path, answers), matching(&rule.path, words));
        let before = if follows(&rule.path, optimizer, &baseline.rules) { &baseline.rules[..] } else { &[] };
        let before = optimizer.play(before, &left, &matching, &mut rule.path.clone()).turns;
        let after = optimizer.play(&best.rules, &left, &matching, &mut rule.path.clone()).turns;

        changes.push((Rule { path: rule.path.clone(), guess: new }, after - before));
    }

    // Use the same order as the strategy, with the largest situations first and follow-ups below their rule.
    changes.sort_by_cached_key(|(rule, _)| (1..=rule.path.len()).map(|i| {
        let path = &rule.path[..i];
        (std::cmp::Reverse(matching(path, answers).len()), path[i-1].1)
    }).collect::<Vec<_>>());

    for (rule, turns) in &changes {
        let word = characteristics.iter().find(|(r, _)| r.path == rule.path).map(|(_, word)| format!(" {word}"));

        // Avoid writing -0.0.
        let turns = (turns * 10.0).round() / 10.0 + 0.0;
        let turns = if turns == 0.0 { "0.0".into() } else { format!("{turns:+.1}") };
        let parents = changes.iter().filter(|(r, _)| r.path.len() < rule.path.len() && rule.path.starts_with(&r.path)).count();
        report += &format!("{turns:>6}: {:indent$}{} > {}{}\n", "", situation(rule), action(rule.guess), word.unwrap_or_default(), indent = 4 * parents);
    }

    if changes.is_empty() { report += "None\n"; }

    report
}

fn action(guess: WordleGuess) -> String {
    match guess {
        Random => "*".into(),
        Specific(word) => word.to_string().to_ascii_uppercase(),
    }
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

fn situation(rule: &Rule) -> String {
    // Show each response beside the guess that produced it so a later rule can be played by hand.
    rule.path.iter().map(|(word, response)| format!("{} {}", action(Specific(*word)), response.to_knowns_string(word)))
        .collect::<Vec<_>>().join(" ")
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

        // Read guesses from search output, ignoring the previous scores. Older output has cluster vectors instead of a table.
        let text = "Top 1 (best first):\n1 turns: [clint, soare] [1]\n\n| Guesses | Turns |\n| ------- | ----: |\n| CRUST   |   2.0 |";

        let mut evaluated = Vec::new();
        let results = compare(Input::Finalists(text.into()), &answers, &valid, &options, |guesses, depth| {
            evaluated.push((guesses.to_vec(), depth));
        }).unwrap();

        // Use the default depth for each opening, even if their lengths differ.
        assert_eq!(evaluated, vec![(wv("clint, soare"), 4), (wv("crust"), 3)]);

        // The second opening wins immediately. CLINT leaves CRUST and CURST.
        assert_eq!(results[0].0, wv("crust"));
        assert_eq!(results[0].1.score.turns, 1.0);
        assert_eq!(results[1].1.score.turns, 2.5);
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
            turns, cost: turns, letters, clusters: 0, rules: vec![Rule { path: Vec::new(), guess: Random }; rules],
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
        let valid = wv("clint, soare, crust, curst, cryst");
        let input = "(*, 1) -> clint\n    (*, 1) -> soare\n        (> s..r., 1) -> curst";

        // With one exception, play CRUST instead of SOARE and drop the CURST follow-up.
        for (budget, expected) in [(0, 11.0 / 3.0), (1, 2.0)] {
            let tree = WordleTree::parse(input.lines()).unwrap();
            let result = optimize(&guesses, Some(tree), &answers, &valid, 4, &Options { budget, shortlist: 0, ..Options::new(&valid) }).unwrap();

            assert_eq!(result.score.turns, expected);
            assert!(result.report.contains("| input 1 |   4.0 |    4.000 |"));
            assert!(!result.strategy.contains("curst"));

            // The savings cover the follow-up lost with the old guess.
            let change = if budget == 0 { "-0.3: CLINT C...T SOARE s..r. > *" } else { "-2.0: CLINT C...T > CRUST" };
            assert!(result.report.contains(change), "{}", result.report);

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
    fn reuse_words_when_cheap() {
        let guesses = wv("soare, clint");
        let answers = wv("digit, fight, might, tight, wight, bobby, booby, buddy, buggy, dummy, fuzzy, guppy, mummy, puffy, puppy");
        let mut valid = answers.clone();
        valid.extend(wv("clint, soare, tumid, timid, fowth, dumpy, pudgy, gybed, midgy, womby"));

        let mut last = None;
        for word_cost in [0.0, 0.5, 100.0] {
            let options = Options { word_cost, budget: 10, shortlist: 0, ..Options::new(&valid) };
            let plan = optimize(&guesses, None, &answers, &valid, 4, &options).unwrap();

            // A higher cost never needs more words or saves turns.
            if let Some((words, turns)) = last {
                assert!(plan.words <= words);
                assert!(plan.score.turns >= turns);
            }

            last = Some((plan.words, plan.score.turns));
        }

        // If learning a word costs too much, play without exceptions.
        let fixed = rank::score_opening(&answers, &valid, &guesses, Scoring::RandomValid);
        assert_eq!(last.unwrap().0, 0);
        assert!(last.unwrap().1 <= fixed.turns + 1e-9);
    }

    #[test]
    fn characteristic_words() {
        let mut answers = Word::parse_file(FilePath::new("../data/2315/answers.txt"));
        answers.sort();
        let valid = Word::parse_file(FilePath::new("../data/2315/valid.txt"));
        let guesses = wv("clint, soare");
        let options = Options { budget: 1, depth: Some(2), ..Options::new(&answers) };
        let optimizer = Optimizer { valid: &valid, actual: answers.iter().copied().collect(), opening: &guesses, depth: 2, options: &options };

        // WERSH leaves FOIST, HOIST, JOIST and MOIST together, or three of those if H is known.
        let rule = Rule { path: vec![(w("clint"), Response::from_knowns_str("..I.T").unwrap())], guess: Specific(w("wersh")) };
        assert_eq!(optimizer.characteristic(&rule, &[rule.clone()], &answers, &answers), Some(w("foist")));

        // With a rule for that cluster, choose a word from another one.
        let mut path = rule.path.clone();
        path.push((w("wersh"), Response::score(w("wersh"), w("foist"))));
        let next = Rule { path, guess: Specific(w("jumbo")) };
        let word = optimizer.characteristic(&rule, &[rule.clone(), next], &answers, &answers).unwrap();
        assert_ne!(Response::score(w("wersh"), word), Response::score(w("wersh"), w("foist")));

        // Keep words from the input, including one for a standard guess. Replace one which isn't possible.
        let input = "(*, 0) -> clint\n    (*, 0) -> soare\n    (> ..I.T, 17) -> wersh moist\n    (> C.I.., 11) -> soare cried\n    (> .L.N., 16) -> beaks crane";
        let tree = || WordleTree::parse(input.lines()).unwrap();
        let mut rules = Vec::new();
        for (response, guess) in [("..I.T", "wersh"), (".L.N.", "beaks")] {
            rules.push(Rule { path: vec![(w("clint"), Response::from_knowns_str(response).unwrap())], guess: Specific(w(guess)) });
        }

        let words: Vec<Word> = optimizer.characteristics(Some(&tree()), &rules, &answers, &answers).iter().map(|(_, word)| *word).collect();
        assert_eq!(words, wv("moist, flank, cried"));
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
        assert!(result.report.contains("| input 92 |  9,759.4 |    4.216 |   7,240 |"), "{}", result.report);

        // Without exceptions, the cost should match 'score random-valid CLINT SOARE'.
        let fixed = rank::score_opening(&answers, &valid, guesses, Scoring::RandomValid);
        assert!((fixed.turns - result.score.turns).abs() < 1e-7);
        assert_eq!(fixed.letters_found, result.score.letters_found);
    }
}
