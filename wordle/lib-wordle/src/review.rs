use std::collections::{BTreeSet, HashMap, HashSet};
use crate::{check, rank, response::Response, word::Word, wordle_tree::tree_player::TreePlayer};

/*
   Review a log of games played by hand to see how play compared to a strategy.

   Log Format:
     === 12/28/2026, Game 2, OVINE ===
     CLINT
     GREYS
     WHINE
     OPINE
     OVINE

     Turn 2: WHINE, OPINE

   Guesses are in order and end with the answer. "Turn N" lists the possible answers noticed after guess N.
   A lost game has six wrong guesses, with or without the answer after them. The answer is '?' if unknown.
*/

const MAX_GUESSES: usize = 6;
const LOSS_TURNS: usize = MAX_GUESSES + 1;

// Ignore floating point noise when comparing expected turns.
const EPSILON: f64 = 1e-9;

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub date: String,
    pub number: usize,
    pub answer: Option<Word>,
    pub guesses: Vec<Word>,                 // Every row, including the answer.
    pub noted: Vec<(usize, Vec<Word>)>,     // (N, possible answers noticed after guess N)
}

impl Game {
    fn parse_header(line: &str) -> Option<Game> {
        let parts = line.strip_prefix("===")?.strip_suffix("===")?.split(',').map(str::trim).collect::<Vec<_>>();
        let [date, number, answer] = parts[..] else { return None; };
        let answer = if answer == "?" { None } else { Some(Word::new(answer)?) };

        Some(Game {
            date: date.to_string(),
            number: number.strip_prefix("Game ")?.parse().ok()?,
            answer,
            guesses: Vec::new(),
            noted: Vec::new(),
        })
    }

    /// The guesses really played. A lost game can have the answer in one more row.
    fn played(&self) -> &[Word] {
        &self.guesses[..self.guesses.len().min(MAX_GUESSES)]
    }

    fn won(&self) -> bool {
        self.answer.is_some() && self.played().last().copied() == self.answer
    }

    fn turns(&self) -> usize {
        if self.won() { self.guesses.len() } else { LOSS_TURNS }
    }

    /// Explain why this game can't be scored, if it can't.
    fn problem(&self) -> Option<&str> {
        let Some(answer) = self.answer else { return Some("the answer is unknown"); };

        if self.guesses.len() > LOSS_TURNS { return Some("there are too many guesses"); }
        if self.guesses.len() < MAX_GUESSES && self.guesses.last() != Some(&answer) { return Some("the last guess isn't the answer"); }
        if self.guesses.len() == LOSS_TURNS && self.guesses.last() != Some(&answer) { return Some("there are too many guesses"); }
        if self.guesses.iter().rev().skip(1).any(|g| *g == answer) { return Some("there are guesses after the answer"); }
        None
    }

    fn name(&self) -> String {
        format!("{}, Game {}", self.date, self.number)
    }
}

/// Parse a game log. Returns the games and a warning for each line or game which couldn't be read.
pub fn parse_log(text: &str) -> (Vec<Game>, Vec<String>) {
    let mut games: Vec<Game> = Vec::new();
    let mut warnings = Vec::new();

    // Only read guesses directly under the header, and leave out games with an unreadable guess.
    let mut current: Option<Game> = None;
    let mut in_guesses = false;
    let mut unreadable = false;

    for (i, line) in text.lines().enumerate() {
        let line = line.trim().trim_start_matches('\u{feff}');

        if line.is_empty() {
            in_guesses &= current.as_ref().is_some_and(|g| g.guesses.is_empty());
        } else if line.starts_with("===") {
            games.extend(current.take().filter(|_| !unreadable));
            current = Game::parse_header(line);
            in_guesses = true;
            unreadable = false;

            if current.is_none() { warnings.push(format!("Line {}: Skipped game with unreadable header '{line}'", i + 1)); }
        } else if let Some(game) = &mut current {
            if let Some((turn, words)) = parse_noted(line) {
                in_guesses = false;

                let mut noted = Vec::new();
                for word in words.split(',').map(str::trim) {
                    match Word::new(word) {
                        Some(word) => noted.push(word),
                        None => warnings.push(format!("Line {}: Ignored '{word}', which isn't five letters ({})", i + 1, game.name())),
                    }
                }
                game.noted.push((turn, noted));
            } else if let Some(guess) = Word::new(line).filter(|_| in_guesses) {
                game.guesses.push(guess);
            } else if in_guesses {
                unreadable = true;
                warnings.push(format!("Line {}: Skipped {} with unreadable guess '{line}'", i + 1, game.name()));
            } else {
                warnings.push(format!("Line {}: Ignored '{line}'", i + 1));
            }
        } else {
            warnings.push(format!("Line {}: Ignored '{line}'", i + 1));
        }
    }

    games.extend(current.take().filter(|_| !unreadable));
    (games, warnings)
}

/// Parse "Turn 2: WHINE, OPINE" into the turn and the list of words.
fn parse_noted(line: &str) -> Option<(usize, &str)> {
    let (turn, words) = line.strip_prefix("Turn ")?.split_once(':')?;
    Some((turn.trim().parse().ok()?, words))
}

/// The first turn in a game which didn't follow the strategy.
#[derive(Clone, Debug, PartialEq)]
pub struct Deviation {
    pub game: usize,
    pub turn: usize,
    pub planned: Option<Word>,      // None when the strategy was to guess any matching word.
    pub guess: Word,
}

/// How quickly the answer was guessed after noticing it, compared to guessing the noted words randomly.
#[derive(Clone, Debug, PartialEq)]
pub struct Luck {
    pub game: usize,
    pub gained: f64,                // Turns saved. Negative if guessed later than average.
    pub used_other_guess: bool,     // Whether any guess after noticing the answer wasn't one of the noted options.
}

/// A guess which couldn't be the answer and wasn't better than the median possible answer.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayError {
    pub game: usize,
    pub turn: usize,
    pub guess: Word,
    pub turns: f64,                 // Average total turns after this guess.
    pub median: f64,                // Average total turns after the median answer.
    pub planned: bool,              // Whether the strategy said to make this guess.
}

pub struct Review {
    pub games: Vec<Game>,
    pub expected: Vec<f64>,         // Average turns for the strategy to solve each game.
    pub deviations: Vec<Deviation>,
    pub luck: Vec<Luck>,
    pub errors: Vec<PlayError>,
    pub words: BTreeSet<Word>,      // Every word noted or guessed.
    pub warnings: Vec<String>,
}

/// Compare games to a strategy. Guess randomly from 'words', which must include the answers.
pub fn review(log: &str, player: &mut TreePlayer, answers: &Vec<Word>, words: &Vec<Word>, valid: &Vec<Word>) -> Review {
    let (all_games, warnings) = parse_log(log);
    let mut result = Review {
        games: Vec::new(),
        expected: Vec::new(),
        deviations: Vec::new(),
        luck: Vec::new(),
        errors: Vec::new(),
        words: BTreeSet::new(),
        warnings,
    };

    let valid: HashSet<Word> = valid.iter().copied().collect();
    let original: HashSet<Word> = answers.iter().copied().collect();
    let mut seen = HashSet::new();
    let mut shared_scorer = Scorer::new(answers);

    for game in all_games {
        // Include words from games which can't be scored.
        result.words.extend(&game.guesses);
        result.words.extend(game.noted.iter().flat_map(|(_, words)| words));

        if let Some(problem) = game.problem() {
            result.warnings.push(format!("Skipped {}: {problem}", game.name()));
            continue;
        }

        if !seen.insert((game.date.clone(), game.number)) {
            result.warnings.push(format!("Skipped {}: it is in the log more than once", game.name()));
            continue;
        }

        for guess in game.guesses.iter().filter(|g| !valid.contains(g)) {
            result.warnings.push(format!("{}: {} isn't in the valid word list", game.name(), upper(*guess)));
        }

        for (turn, _) in game.noted.iter().filter(|(turn, _)| *turn == 0 || *turn >= game.turns()) {
            result.warnings.push(format!("{}: Ignored options for turn {turn}, which had no guess after it", game.name()));
        }

        // Games can have answers which weren't in the original list. Add them last, as 'assess' does.
        let answer = game.answer.unwrap();
        let mut game_answers = answers.clone();
        let mut game_words = words.clone();
        if !original.contains(&answer) { game_answers.push(answer); }
        if !game_words.contains(&answer) { game_words.push(answer); }

        // Expected turns can only be reused between games with the same possible answers.
        let mut own_scorer;
        let scorer = if original.contains(&answer) {
            &mut shared_scorer
        } else {
            own_scorer = Scorer::new(&game_answers);
            &mut own_scorer
        };

        let index = result.games.len();
        result.expected.push(check::expected_turns(player, answer, &game_answers, &game_words));
        result.luck.extend(find_luck(index, &game, answer, &valid));
        review_guesses(index, &game, answer, player, game_answers, game_words, scorer, &mut result);
        result.games.push(game);
    }

    result
}

/// Replay a game to find where it left the strategy and any errors.
fn review_guesses(index: usize, game: &Game, answer: Word, player: &mut TreePlayer, mut answers_left: Vec<Word>, mut words_left: Vec<Word>, scorer: &mut Scorer, result: &mut Review) {
    let guesses = game.played();
    let mut on_strategy = true;

    for (i, guess) in guesses.iter().enumerate() {
        let turn = i + 1;
        let fits = fits(*guess, answer, &guesses[..i]);

        // Situations in the tree only apply until the first different guess.
        let mut planned = None;
        if on_strategy {
            planned = player.choose(&game.guesses, turn, &answers_left);

            // With one or two words left, guessing one is right even if the strategy has another guess.
            let guess_now = turn > 1 && rank::guess_now(&words_left);
            on_strategy = planned == Some(*guess) || (fits && (planned.is_none() || guess_now));

            if !on_strategy {
                let planned = planned.filter(|_| !guess_now);
                result.deviations.push(Deviation { game: index, turn, planned, guess: *guess });
            }
        }

        if !fits {
            let turns = scorer.turns_after(*guess, &answers_left, &words_left);
            let median = scorer.median_turns(&answers_left, &words_left);

            if turns > median - EPSILON {
                let planned = planned == Some(*guess);
                result.errors.push(PlayError { game: index, turn, guess: *guess, turns: turn as f64 + turns, median: turn as f64 + median, planned });
            }
        }

        let response = Response::score(*guess, answer);
        answers_left.retain(|a| Response::score(*guess, *a) == response);
        words_left.retain(|a| Response::score(*guess, *a) == response);
    }
}

/// Compare the turns taken after first noticing the answer to randomly guessing the options noted then.
fn find_luck(index: usize, game: &Game, answer: Word, valid: &HashSet<Word>) -> Option<Luck> {
    let turn = game.noted.iter()
        .filter(|(turn, words)| *turn > 0 && *turn < game.turns() && words.contains(&answer))
        .map(|(turn, _)| *turn).min()?;

    // Only count noted words which could really be guessed and could still be the answer.
    let guesses = game.played();
    let mut options = game.noted.iter().filter(|(t, _)| *t == turn).flat_map(|(_, words)| words).copied()
        .filter(|w| *w == answer || (valid.contains(w) && fits(*w, answer, &guesses[..turn])))
        .collect::<Vec<_>>();
    options.sort();
    options.dedup();

    let average = rank::random_turns_for(&options, &HashSet::from([answer]), &mut HashMap::new());
    let actual = (game.turns() - turn) as f64;
    let used_other_guess = guesses[turn..].iter().any(|g| !options.contains(g));
    Some(Luck { game: index, gained: average - actual, used_other_guess })
}

/// Return whether a word could still be the answer after these guesses.
fn fits(word: Word, answer: Word, guesses: &[Word]) -> bool {
    guesses.iter().all(|g| Response::score(*g, word) == Response::score(*g, answer))
}

/// Finds average turns left, reusing results for situations already seen.
struct Scorer {
    answers: HashSet<Word>,
    turns: HashMap<Vec<Word>, f64>,
    medians: HashMap<Vec<Word>, f64>,
}

impl Scorer {
    fn new(answers: &Vec<Word>) -> Scorer {
        Scorer { answers: answers.iter().copied().collect(), turns: HashMap::new(), medians: HashMap::new() }
    }

    /// Find the average turns still needed after a guess, playing randomly from the matching words.
    fn turns_after(&mut self, guess: Word, answers_left: &Vec<Word>, words_left: &Vec<Word>) -> f64 {
        let mut map = HashMap::new();
        rank::split(words_left, guess, &mut map);
        let total = map.values().map(|cluster| rank::random_turns_for(cluster, &self.answers, &mut self.turns)).sum::<f64>();
        total / answers_left.len() as f64
    }

    /// Find the median of the average turns still needed after guessing each possible answer.
    fn median_turns(&mut self, answers_left: &Vec<Word>, words_left: &Vec<Word>) -> f64 {
        if let Some(median) = self.medians.get(words_left) { return *median; }

        let mut turns = answers_left.iter().map(|a| self.turns_after(*a, answers_left, words_left)).collect::<Vec<_>>();
        turns.sort_by(f64::total_cmp);
        let median = (turns[(turns.len() - 1) / 2] + turns[turns.len() / 2]) / 2.0;

        self.medians.insert(words_left.clone(), median);
        median
    }
}

impl Review {
    /// Write the review. 'common' has the words which might look like answers.
    pub fn to_string(&self, common: &Vec<Word>, valid: &Vec<Word>) -> String {
        let mut result = String::new();

        if !self.warnings.is_empty() {
            result += &format!("=== Warnings ({}) ===\n", self.warnings.len());
            for warning in &self.warnings { result += &format!("{warning}\n"); }
            result.push('\n');
        }

        if !self.games.is_empty() { self.add_games(&mut result); }
        self.add_words(common, valid, &mut result);
        result
    }

    fn add_games(&self, result: &mut String) {
        // Turns
        let count = self.games.len() as f64;
        let actual = self.games.iter().map(Game::turns).sum::<usize>() as f64;
        let expected = self.expected.iter().sum::<f64>();
        let losses = self.games.iter().filter(|g| !g.won()).count();

        *result += &format!("=== Turns ({} games, {} to {}) ===\n", self.games.len(), self.games[0].date, self.games.last().unwrap().date);
        *result += &format!("Played:   {actual:.0} ({:.3} avg)\n", actual / count);
        *result += &format!("Strategy: {expected:.2} ({:.3} avg)\n", expected / count);
        let difference = no_negative_zero(actual - expected);
        let description = if difference > 0.0 { "worse than" } else if difference < 0.0 { "better than" } else { "same as" };
        *result += &format!("Result:   {difference:+.2} turns, {description} expected ({:+.3} avg)\n", difference / count);
        if losses > 0 { *result += &format!("Losses:   {losses}, counted as {LOSS_TURNS} turns each\n"); }

        // Deviations
        *result += &format!("\n=== Strategy Not Followed ({} games) ===\n", self.deviations.len());
        if !self.deviations.is_empty() {
            *result += "Date        Game  Answer  Turn  Strategy  Guess\n";
            for d in &self.deviations {
                let planned = d.planned.map_or("*".to_string(), upper);
                *result += &format!("{}  {:>4}  {:<8}  {}\n", self.game_columns(d.game), d.turn, planned, upper(d.guess));
            }
            *result += "Only the first difference in each game is shown.\n* = guess any word which fits\n";
        }

        // Luck
        let sum = |filter: &dyn Fn(&&Luck) -> bool| self.luck.iter().filter(filter).map(|l| l.gained).sum::<f64>();
        let other_count = self.luck.iter().filter(|l| l.used_other_guess).count();
        *result += &format!("\n=== Total Luck: {:+.2} turns ===\n", no_negative_zero(sum(&|_| true)));
        *result += &format!("{:+.2} from {} games guessing only the options you noted\n", no_negative_zero(sum(&|l| !l.used_other_guess)), self.luck.len() - other_count);
        *result += &format!("{:+.2} from {} games making another guess after noting the answer\n", no_negative_zero(sum(&|l| l.used_other_guess)), other_count);
        *result += "Positive = guessed the answer sooner than average for randomly guessing the options noted with it.\n";

        // Errors
        *result += &format!("\n=== Total Errors: {} ===\n", self.errors.len());
        if !self.errors.is_empty() {
            *result += "Date        Game  Answer  Turn  Guess  Expected  Median\n";
            for e in &self.errors {
                *result += &format!("{}  {:>4}  {}  {:>8.2}  {:>6.2}{}\n", self.game_columns(e.game), e.turn, upper(e.guess), e.turns, e.median, if e.planned { "  s" } else { "" });
            }
            *result += "Expected = average total turns after the guess. Median = the same for the median possible answer.\n";
            if self.errors.iter().any(|e| e.planned) { *result += &format!("s = strategy guess ({} of these)\n", self.errors.iter().filter(|e| e.planned).count()); }
        }
    }

    fn add_words(&self, common: &Vec<Word>, valid: &Vec<Word>, result: &mut String) {
        let common: HashSet<Word> = common.iter().copied().collect();
        let valid: HashSet<Word> = valid.iter().copied().collect();
        let (known, others): (Vec<Word>, Vec<Word>) = self.words.iter().partition(|w| common.contains(w));
        let (obscure, invalid): (Vec<Word>, Vec<Word>) = others.iter().partition(|w| valid.contains(w));

        *result += &format!("\n=== Words Noted or Guessed ({}) ===\n", self.words.len());
        add_word_list("Common", &known, result);
        add_word_list("Obscure", &obscure, result);
        add_word_list("Not valid", &invalid, result);
    }

    fn game_columns(&self, index: usize) -> String {
        let game = &self.games[index];
        format!("{:<10}  {:>4}  {:<6}", game.date, game.number, game.answer.map_or(String::new(), upper))
    }
}

fn add_word_list(name: &str, words: &Vec<Word>, result: &mut String) {
    *result += &format!("\n{name} ({}):\n", words.len());
    for line in words.chunks(16) {
        *result += &line.iter().map(|w| upper(*w)).collect::<Vec<_>>().join(" ");
        result.push('\n');
    }
}

fn upper(word: Word) -> String {
    word.to_string().to_ascii_uppercase()
}

fn no_negative_zero(value: f64) -> f64 {
    if value.abs() < 0.005 { 0.0 } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{w, wv, wordle_tree::WordleTree};

    const TREE: &str = "(*, 0) -> soare\n    (*, 0) -> clint";

    fn run(log: &str, answers: &str, words: &str) -> Review {
        let (answers, words) = (wv(answers), wv(words));
        let mut valid = words.clone();
        valid.extend(wv("soare, clint, waltz, dumpy, vozhd"));
        let tree = WordleTree::parse(TREE.lines()).unwrap();
        review(log, &mut TreePlayer::new(&tree), &answers, &words, &valid)
    }

    #[test]
    fn parse() {
        let (games, warnings) = parse_log("\u{feff}=== 12/9/2026, Game 1, FIGHT ===\r\nSOARE\r\nFIGHT\r\n\r\nTurn 1: MIGHT, FIGHT\r\n\r\n\
            === 12/9/2026, Game 2, ? ===\nSOARE\n\nTurn 1: LONGER, light\n\nSome commentary\n\n\
            === 12/10/2026, Game 1, FIGHT ===\nSOARE\nF?GHT\nFIGHT\n\n=== BAD ===\nSOARE\n");

        assert_eq!(games.len(), 2);
        assert_eq!(games[0], Game { date: "12/9/2026".to_string(), number: 1, answer: Some(w("fight")), guesses: wv("soare, fight"), noted: vec![(1, wv("might, fight"))] });
        assert_eq!(games[1].answer, None);
        assert_eq!(games[1].noted, vec![(1, wv("light"))]);

        // 'LONGER', the commentary, the unreadable guess, the bad header, and the guess under it.
        assert_eq!(warnings.len(), 5);
        assert!(warnings[2].contains("F?GHT"));
    }

    #[test]
    fn losses() {
        // Losses take seven turns with or without a row for the answer.
        let six = "=== 1/1/2026, Game 1, FIGHT ===\nSOARE\nCLINT\nLIGHT\nMIGHT\nNIGHT\nRIGHT\n";
        for log in [six.to_string(), format!("{six}FIGHT\n")] {
            let (games, _) = parse_log(&log);
            assert_eq!(games[0].problem(), None);
            assert!(!games[0].won());
            assert_eq!(games[0].turns(), 7);
        }

        // Finding the answer on the sixth guess is a win.
        let (games, _) = parse_log(&six.replace("RIGHT", "FIGHT"));
        assert!(games[0].won());
        assert_eq!(games[0].turns(), 6);

        // Incomplete games can't be scored.
        let (games, _) = parse_log("=== 1/1/2026, Game 1, FIGHT ===\nSOARE\nCLINT\n");
        assert!(games[0].problem().is_some());
    }

    #[test]
    fn turns_and_luck() {
        // SOARE and CLINT leave three words which can't tell each other apart, so 2 + (1 + 2 + 3) / 3 turns.
        let log = "=== 1/1/2026, Game 1, FIGHT ===\nSOARE\nCLINT\nFIGHT\n\nTurn 2: FIGHT, MIGHT, EIGHT, WIGHT, XIGHT\n\n\
                   === 1/1/2026, Game 2, FIGHT ===\nSOARE\nCLINT\nMIGHT\nWIGHT\nFIGHT\n\nTurn 2: MIGHT, WIGHT\nTurn 3: WIGHT, FIGHT\n\n\
                   === 1/2/2026, Game 1, FIGHT ===\nSOARE\nCLINT\nFIGHT\n";
        let result = run(log, "fight, might, wight", "fight, might, wight, eight");
        assert_eq!(result.expected, vec![4.0; 3]);
        assert!(result.deviations.is_empty() && result.errors.is_empty());

        // First: EIGHT doesn't fit and XIGHT isn't valid, so one of three options. Second: noticed among two options.
        // Third: never noted.
        assert_eq!(result.luck, vec![
            Luck { game: 0, gained: 1.0, used_other_guess: false },
            Luck { game: 1, gained: -0.5, used_other_guess: false },
        ]);
    }

    #[test]
    fn deviations_and_errors() {
        let answers = "fight, might, wight, dight";
        let game = |guesses: &str| format!("=== 1/1/2026, Game 1, FIGHT ===\n{}", guesses.replace(' ', "\n"));

        // Guessing before the strategy says to is a difference, but it fits, so it isn't an error.
        let result = run(&game("SOARE FIGHT"), answers, answers);
        assert_eq!(result.deviations, vec![Deviation { game: 0, turn: 2, planned: Some(w("clint")), guess: w("fight") }]);
        assert!(result.errors.is_empty());

        // DUMPY can't be the answer, but separates DIGHT and MIGHT, so it beats the median. Not following '*' isn't always an error.
        let result = run(&game("SOARE CLINT DUMPY FIGHT"), answers, answers);
        assert_eq!(result.deviations, vec![Deviation { game: 0, turn: 3, planned: None, guess: w("dumpy") }]);
        assert!(result.errors.is_empty());

        // VOZHD only separates DIGHT. Average turns left are (1 + 1 + 2 + 3) / 4, worse than (0 + 1 + 2 + 3) / 4.
        // WALTZ after that is useless. Only the first difference is listed, but both errors are.
        let result = run(&game("SOARE CLINT VOZHD WALTZ FIGHT"), answers, answers);
        assert_eq!(result.deviations.len(), 1);
        assert_eq!(result.errors.iter().map(|e| (e.turn, e.guess, e.planned)).collect::<Vec<_>>(), vec![(3, w("vozhd"), false), (4, w("waltz"), false)]);
        assert_eq!((result.errors[0].turns, result.errors[0].median), (4.75, 4.5));

        // With two words left, guess or follow the strategy. CLINT isn't a difference, but it is an error.
        let result = run(&game("SOARE CLINT EIGHT").replace("FIGHT", "EIGHT"), "eight, weigh", "eight, weigh");
        assert!(result.deviations.is_empty());
        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].planned);
        assert!(run(&game("SOARE FIGHT"), "fight, might", "fight, might").deviations.is_empty());
    }

    #[test]
    fn other_answers_and_words() {
        // Score answers missing from the original list. Words come from every game, even if it can't be scored.
        let log = "=== 1/1/2026, Game 1, EIGHT ===\nSOARE\nEIGHT\n\nTurn 1: EIGHT, EIGHX\n\n\
                   === 1/1/2026, Game 1, EIGHT ===\nSOARE\nEIGHT\n\n=== 1/1/2026, Game 2, ? ===\nSOARE\nMIGHT\n";
        let result = run(log, "fight, might", "fight, might");
        assert_eq!(result.games.len(), 1);
        assert_eq!(result.expected, vec![2.0]);
        assert_eq!(result.words, wv("soare, eight, eighx, might").into_iter().collect());

        // Not in the valid list, repeated, and unknown answer.
        assert_eq!(result.warnings.len(), 3);

        let text = result.to_string(&wv("eight, might"), &wv("eight, might, soare"));
        assert!(text.contains("Result:   +0.00 turns, same as expected"));
        assert!(text.contains("Common (2):\nEIGHT MIGHT\n"));
        assert!(text.contains("Obscure (1):\nSOARE\n"));
        assert!(text.contains("Not valid (1):\nEIGHX\n"));
    }
}
