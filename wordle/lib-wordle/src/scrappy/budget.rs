//! Allocate a limited number of exceptions across disjoint response branches.
//! Compare the default, the supplied strategy's play, and the best single change
//! from improve. The budget allocation is exact over those choices.
use super::{best_change, children};
use crate::{rank::{self, Score}, response::Response, word::Word,
    wordle_tree::{WordleGuess, WordleTree, WordleTreeIdentifier, WordleTreeToStringOptions}};
use std::collections::{HashMap, HashSet};
use WordleGuess::{Random, Specific};
use WordleTreeIdentifier::{Any, Response as On};

type Path = Vec<(Word, Response)>;

#[derive(Clone)]
struct Rule {
    path: Path,
    guess: WordleGuess,
}

#[derive(Clone, Default)]
struct Plan {
    turns: f64,
    letters: usize,
    rules: Vec<Rule>,
}

impl Plan {
    fn better_than(&self, other: &Plan) -> bool {
        if (self.turns - other.turns).abs() > 1e-8 { return self.turns < other.turns; }
        if self.letters != other.letters { return self.letters > other.letters; }
        self.rules.len() < other.rules.len()
    }

    fn add(&mut self, other: &Plan) {
        self.turns += other.turns;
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
            if plan.rules.len() == last.rules.len() { best.pop(); }
        }
        best.push(plan);
    }
    best
}

fn combine(mut left: Vec<Plan>, right: Vec<Plan>, budget: usize) -> Vec<Plan> {
    if right.len() == 1 && right[0].rules.is_empty() {
        for plan in &mut left { plan.add(&right[0]); }
        return left;
    }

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

fn planned(guess: Word, answers: &[Word], path: &Path) -> Plan {
    let mut letters = guess.letters_in_word();
    for (previous, _) in path { letters &= !previous.letters_in_word(); }
    let found = answers.iter().map(|w| (letters & w.letters_in_word()).count_ones() as usize).sum();
    Plan { turns: answers.len() as f64, letters: found, rules: Vec::new() }
}

struct Optimizer<'a> {
    valid: &'a Vec<Word>,
    actual: HashSet<Word>,
    opening: &'a [Word],
    depth: usize,
    shortlist: usize,
}

impl Optimizer<'_> {
    fn random(&self, words: &Vec<Word>) -> Plan {
        let turns = rank::random_turns_for(words, &self.actual, &mut HashMap::new());
        Plan { turns, ..Plan::default() }
    }

    // Score the actual tree, independent of stored estimates. Recompute node
    // statistics so the exported strategy can be read by assess and simulate.
    fn replay(&self, tree: &mut WordleTree, answers: &Vec<Word>, words: &Vec<Word>, path: &mut Path) -> Plan {
        let mut result = match tree.next_guess {
            Random => self.random(words),
            Specific(guess) => {
                let mut result = planned(guess, answers, path);
                for (child, matching) in children(answers, words, guess) {
                    let next = match tree.matching_child(&child) {
                        Some(i) => Some(&mut tree.subtree.as_mut().unwrap()[i]),
                        None => None,
                    };
                    path.push((guess, Response::score(guess, child[0])));
                    let branch = match next {
                        Some(node) => self.replay(node, &child, &matching, path),
                        None => {
                            let mut branch = self.random(&matching);
                            if self.default_guess(path) != Random {
                                branch.rules.push(Rule { path: path.clone(), guess: Random });
                            }
                            branch
                        },
                    };
                    result.add(&branch);
                    path.pop();
                }
                result
            }
        };
        if tree.next_guess != self.default_guess(path) {
            result.rules.push(Rule { path: path.clone(), guess: tree.next_guess });
        }
        tree.answer_count += answers.len();
        tree.outer_total_turns += result.turns + (answers.len() * path.len()) as f64;
        result
    }

    fn default_guess(&self, path: &[(Word, Response)]) -> WordleGuess {
        if path.iter().zip(self.opening).any(|((guess, _), standard)| guess != standard) { return Random; }
        self.opening.get(path.len()).copied().map_or(Random, Specific)
    }

    fn plans(&self, tree: Option<&WordleTree>, answers: &Vec<Word>, words: &Vec<Word>, path: &mut Path, budget: usize) -> Vec<Plan> {
        let standard = self.default_guess(path);
        let mut choices = vec![standard];
        let original = tree.map(|t| t.next_guess);
        if budget > 0 && !path.is_empty() {
            if let Some(existing) = original {
                if existing != standard { choices.push(existing); }
            }
            // Keep the prefix fixed. Try a replacement for the last standard
            // and a specific play wherever random guessing would otherwise start.
            if path.len() < self.depth && path.len() + 1 >= self.opening.len() && (words.len() > 1 || standard != Random) {
                let guesses = path.iter().map(|(word, _)| *word).collect();
                let next = match standard { Specific(word) => Some(word), Random => None };
                let change = best_change(answers, words, self.valid, &guesses, next, self.shortlist);
                let guess = Specific(change.guess);
                if !choices.contains(&guess) && (standard != Random || change.saved() > 1e-9) {
                    choices.push(guess);
                }
            }
        }

        let mut alternatives = Vec::new();
        for guess in choices {
            let cost = usize::from(guess != standard);
            let mut base = match guess {
                Random => self.random(words),
                Specific(word) => planned(word, answers, path),
            };
            if cost > 0 { base.rules.push(Rule { path: path.clone(), guess }); }
            let mut plans = vec![base];
            if let Specific(word) = guess {
                for (child, matching) in children(answers, words, word) {
                    // A replacement invalidates every old descendant on this path.
                    let fallback = WordleTree::new_sentinel();
                    let next = tree.filter(|t| t.next_guess == guess).map(|t| {
                        match t.matching_child(&child) {
                            Some(i) => &t.subtree.as_ref().unwrap()[i],
                            None => &fallback,
                        }
                    });
                    path.push((word, Response::score(word, child[0])));
                    let options = self.plans(next, &child, &matching, path, budget - cost);
                    plans = combine(plans, options, budget);
                    path.pop();
                }
            }
            alternatives.extend(plans);
        }
        prune(alternatives)
    }
}

fn standards(opening: &[Word]) -> WordleTree {
    let mut tree = WordleTree::new(Any, Specific(opening[0]));
    if opening.len() > 1 { tree.add_child_without_rollup(standards(&opening[1..])); }
    tree
}

// Emit only the paths needed to express the rules. A repeated standard
// guess used to route to a later exception doesn't spend another rule.
fn build(opening: &[Word], rules: &[Rule]) -> WordleTree {
    let mut root = standards(opening);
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

pub struct ResultPlan {
    pub score: Score,
    pub report: String,
    pub strategy: String,
}

fn describe(plan: &Plan, count: usize) -> String {
    format!("{:.2} turns ({:.5} avg), {} letters, {} rules", plan.turns, plan.turns / count as f64, plan.letters, plan.rules.len())
}

fn action(guess: WordleGuess) -> String {
    match guess { Random => "*".into(), Specific(word) => word.to_string() }
}

pub fn optimize(guesses: &[Word], mut tree: Option<WordleTree>, answers: &Vec<Word>, valid: &Vec<Word>,
    random_valid: bool, budget: usize, depth: usize, shortlist: usize) -> Result<ResultPlan, String> {
    if guesses.is_empty() { return Err("Expected a fixed first guess.".into()); }
    let words = if random_valid { valid } else { answers };
    let optimizer = Optimizer { valid, actual: answers.iter().copied().collect(), opening: guesses, depth, shortlist };
    let mut path = Vec::new();
    let original = tree.as_mut().map(|t| optimizer.replay(t, answers, words, &mut path));
    let plans = optimizer.plans(tree.as_ref(), answers, words, &mut path, budget);
    let best = plans.last().unwrap();
    let mut output = build(guesses, &best.rules);
    let replay = optimizer.replay(&mut output, answers, words, &mut path);
    if (best.turns - replay.turns).abs() > 1e-6 || best.letters != replay.letters || best.rules.len() != replay.rules.len() {
        return Err("Optimized strategy failed replay.".into());
    }
    let mut strategy = String::new();
    let options = WordleTreeToStringOptions { always_show_identifiers: true, ..WordleTreeToStringOptions::default() };
    output.add_to_string(&options, 0, &mut strategy);

    let mut report = format!("Opening {guesses:?}  {}\n", describe(&plans[0], answers.len()));
    if let Some(input) = &original {
        report += &format!("Input strategy  {}\n", describe(input, answers.len()));
    }
    let baseline = original.as_ref().unwrap_or(&plans[0]);
    let saved = baseline.turns - best.turns;
    let direction = if saved >= 0.0 { "saved" } else { "added" };
    report += &format!("Budget {budget}  {}  ({:.2} turns {direction})\n", describe(best, answers.len()), saved.abs());
    for limit in [10, 25, 50, 75, 100] {
        if limit >= best.rules.len() { break; }
        let plan = plans.iter().rev().find(|p| p.rules.len() <= limit).unwrap();
        report += &format!("  Up to {limit:3} rules  {}\n", describe(plan, answers.len()));
    }
    report += "\nChanges from input (* means random, replacing a guess drops its old follow-ups)\n";
    for rule in &best.rules {
        let old = baseline.rules.iter().find(|r| r.path == rule.path).map_or_else(|| optimizer.default_guess(&rule.path), |r| r.guess);
        if old != rule.guess { report += &change(rule, old, rule.guess); }
    }
    for rule in &baseline.rules {
        if !best.rules.iter().any(|r| r.path == rule.path) {
            // A changed ancestor makes old follow-ups unreachable, not new skip rules.
            if follows(&rule.path, &optimizer, &best.rules) {
                report += &change(rule, rule.guess, optimizer.default_guess(&rule.path));
            }
        }
    }
    Ok(ResultPlan { score: Score { turns: best.turns, letters_found: best.letters }, report, strategy })
}

fn follows(path: &Path, optimizer: &Optimizer, rules: &[Rule]) -> bool {
    for (i, (guess, _)) in path.iter().enumerate() {
        let expected = rules.iter().find(|r| r.path == path[..i]).map(|r| r.guess)
            .unwrap_or_else(|| optimizer.default_guess(&path[..i]));
        if expected != Specific(*guess) { return false; }
    }
    true
}

fn change(rule: &Rule, old: WordleGuess, new: WordleGuess) -> String {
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
    fn allocate_across_branches() {
        let plan = |turns, letters, rules| Plan {
            turns, letters, rules: vec![Rule { path: Vec::new(), guess: Random }; rules],
        };
        // Spending both rules in one branch beats taking the two best single changes.
        let left = vec![plan(20.0, 0, 0), plan(18.0, 2, 1), plan(8.0, 3, 2)];
        let right = vec![plan(10.0, 0, 0), plan(4.0, 2, 1)];
        let plans = combine(left, right, 2);
        assert_eq!(plans.iter().map(|p| p.turns).collect::<Vec<_>>(), vec![30.0, 24.0, 18.0]);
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
        for (budget, expected) in [(0, 3.5), (1, 2.0)] {
            let tree = WordleTree::parse(input.lines()).unwrap();
            let result = optimize(&guesses, Some(tree), &answers, &valid, true, budget, 4, 0).unwrap();
            assert_eq!(result.score.turns, expected);
            assert!(result.report.contains("Input strategy  4.00 turns"));
            assert!(!result.strategy.contains("curst"));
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
        let mut path = vec![(w("clint"), crate::r("bbybg")), (w("soare"), crate::r("bbbbb"))];
        let first = Rule { path: path.clone(), guess: Specific(w("timid")) };
        path.push((w("timid"), Response::score(w("timid"), w("fight"))));
        let second = Rule { path, guess: Specific(w("fowth")) };
        let mut tree = build(&guesses, &[first, second]);
        let optimizer = Optimizer { valid: &valid, actual: answers.iter().copied().collect(), opening: &guesses, depth: 4, shortlist: 0 };
        let result = optimizer.replay(&mut tree, &answers, &valid, &mut Vec::new());
        assert_eq!(result.rules.len(), 2);
        assert_eq!(result.turns, 22.5);
    }

    #[test]
    fn v13_baseline() {
        let mut answers = Word::parse_file(FilePath::new("../data/2315/answers.txt"));
        answers.sort();
        let valid = Word::parse_file(FilePath::new("../data/2315/valid.txt"));
        let input = include_str!("../../../data/v13.txt");
        let tree = WordleTree::parse(input.lines()).unwrap();
        let guesses = opening(&tree);
        assert_eq!(guesses, wv("clint, soare"));
        let result = optimize(&guesses, Some(tree), &answers, &valid, true, 0, 4, 100).unwrap();
        assert!(result.report.contains("Input strategy  9759.42 turns (4.21573 avg), 7240 letters, 102 rules"));
        let fixed = rank::score_opening(&answers, &valid, &guesses, Scoring::RandomValid);
        assert!((fixed.turns - result.score.turns).abs() < 1e-7);
        assert_eq!(fixed.letters_found, result.score.letters_found);
    }
}
