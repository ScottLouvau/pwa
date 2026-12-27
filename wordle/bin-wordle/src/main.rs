use std::{env, fs, path::Path, println, time::Instant};
use lib_wordle::{clubs::Clubs, letter_orders::LetterOrders, response::Response, scrappy, single_use::NeighborSide, word::Word, wordle_tree::{tree_player, WordleTree, WordleTreeToStringOptions}, *};

/*
   I used this code to improve my Wordle play.
   'assess' each day to see how my play compared to my planned strategy and the best possible moves for the situation.
   
   'search' to look for optimized starting guesses.
   'build' to generate strategy files describing how I plan to play.
     Add code to wordle_tree/builders.rs to generate trees for different flexible strategies.
   'simulate' to test how strategy files perform across all answers.
     Strategy files can be edited manually to add specific guessed in particular cases; simulate can test those variations.
   'best' and 'best_all' to look for the best words for specific situations.

   Overall, I wanted a high performing strategy that a human could really play - something without too much memorization,
   and which didn't require me to perfectly find all possible words in a any situation.

   This code allows experimenting with strategies with different levels of complexity to see how they should perform.
*/

// Modes
// =====
const USAGE: &str = "Usage: wordle_v2 <mode> [--set <wordSet>]? <args>...
 assess <strategyPath> <guessesIncludingAnswer>
   ex: assess ../data/v13.txt CLINT SOARE ELATE PLATE
   Assess play compared to a pre-planned strategy.
   Shows how many answers were left, the best guesses, and how the actual next guess compared.
   Simulates 10,000 games with the strategy for that answer to show expected turns to solve.

 analyze <guessesWithOptionalResponses>
   ex: analyze soare gbbby clint (SOARE with green, black, black, black, yellow, then show all possible responses for CLINT...)
   Shows remaining possible answers and the best next guesses.
   If some responses are omitted, will show all possible answers for that guess.
   If all responses are omitted, will show all of the outcomes for the guesses and the cluster of answers for each.

 build <strategy> <startingGuesses>
  Generate a strategy tree file given the strategy name and initial guesses.
  Strategies: 'standard', 'hybrid', 'best', 'first', 'v11'
  
 simulate <game_count> <strategyPath> [--games <answers_file_path> | --answer <single_answer> | --cluster <target_word> <at_turn>]? [--total]
  Simulate games using a strategy tree file. Can run for a specific answer or cluster only to check average turns for specific games.

 expected <strategyPath> : Compute expected 'game count by turn count' bar chart for strategy

 orders          : For a set of letter+position, show possible orders. (Uppercase green, lowercase yellow)
 best            : For a strategy tree and in-cluster word, show best choices after the strategy.
 improve         : Rank changes or optimize openings and strategy files under a rule budget. Run improve for options.
 best_all        : For a set of standard guesses, show the how the best option for each cluster compares to the last guess.
 stats           : For a set of guesses, compute cluster vector, distribution vector (random, ideal, and no-lose-min), average turns, failure rate.
 explain_hybrid  : Show turns for perfect 'hybrid' play (after each guess, when there are 1-2 answers left, guess, otherwise, use next standard)
 
 search          : Rank starting guesses in parallel, optionally resuming from a checkpoint. Run search for options.

 score           : Score fixed guesses and then a particular pattern. Report total and average turns.
 score_answers   : Score answers by 'difficulty' (the sum of cluster size containing this answer across every possible guess)
 score_guesses   : Score each allowed guess by the number of clusters created (number of different tile responses)
 neighbors       : Show the most common neighbors for each letter (to help coming up with possible words when a particular letter is known)
 answer_stats    : Show letter frequency, first letter frequency, and repeated letter odds.
 worst           : Sort guesses by worst first (largest cluster of remaining answers left).
 ";

// perf            : Performance test the primary 'score' function (find tiles for a guess and answer pair)

// TODO:
//  - Separate strategy for continuation from print; figure out how to show the different outcomes.
//  - Change all "print" methods to build a string so that they can be tested and reused better.

fn main() {
    let args: Vec<String> = env::args().collect();
    let args = &args.iter().map(|s| s.as_str()).collect::<Vec<&str>>();
    let mut args: &[&str] = &args[1..];

    if args.len() < 1 {
        println!("{}", USAGE);
        return;
    }

    // Get mode from args
    let mode = args.first().unwrap().to_ascii_lowercase();
    let mode = mode.as_str();
    args = &args[1..];

    // See if word set is overridden; take args if so
    let mut set = "2315";
    if let Some(next) = args.first() {
        if *next == "--set" {
            if let Some(override_set) = args.get(1) {
                set = override_set;
                args = &args[2..];
            }
        }
    }

    let mut _answers = Word::parse_file(&Path::new(&format!("../data/{set}/answers.txt")));
    let mut _valid = Word::parse_file(&Path::new(&format!("../data/{set}/valid.txt")));

    // Note: Answers must be sorted for tree identifiers to be correct
    _answers.sort();

    let start = Instant::now();

    match mode {
        "improve" => {
            const USAGE: &str = "Usage: wordle improve [random-valid|random-answers] [--min <turns>] [--depth <turn>] [--shortlist <count>] [--budget N] [--output FILE] <startingGuesses>... | --strategy FILE | --finalists FILE";
            let random_valid = match args.first() {
                Some(&"random-answers") => { args = &args[1..]; false },
                Some(&"random-valid") => { args = &args[1..]; true },
                _ => true,
            };

            fn usage() -> ! {
                eprintln!("{USAGE}");
                eprintln!("--budget limits total exceptions. --strategy reads a tree, --finalists reads search output. Both default to 100 rules.");
                eprintln!("--output saves the winning tree to a new file. Budget mode considers all positive savings and defaults to two turns past the opening.");
                eprintln!("Without a budget, --min defaults to 3 turns saved and --depth defaults to one turn past the opening.");
                eprintln!("--shortlist defaults to 100 candidates above 256 matching words. Use 0 to score all guesses (expensive).");
                std::process::exit(1);
            }

            let mut minimum = None;
            let mut budget = None;
            let mut strategy = None;
            let mut finalists = None;
            let mut output = None;
            let mut depth = None;
            let mut shortlist = 100;
            while let Some(option) = args.first().filter(|s| s.starts_with("--")) {
                if args.len() < 2 { usage(); }
                match *option {
                    "--min" => minimum = Some(args[1].parse::<f64>().unwrap_or_else(|_| usage())),
                    "--budget" => budget = Some(args[1].parse().unwrap_or_else(|_| usage())),
                    "--strategy" => strategy = Some(args[1]),
                    "--finalists" => finalists = Some(args[1]),
                    "--output" => output = Some(args[1]),
                    "--depth" => depth = Some(args[1].parse().unwrap_or_else(|_| usage())),
                    "--shortlist" => shortlist = args[1].parse().unwrap_or_else(|_| usage()),
                    _ => usage(),
                }
                args = &args[2..];
            }

            if budget.is_some() || strategy.is_some() || finalists.is_some() {
                let inputs = usize::from(strategy.is_some()) + usize::from(finalists.is_some()) + usize::from(!args.is_empty());
                if minimum.is_some() || inputs != 1 { usage(); }
                let guesses = read_valid_guesses(args, &_valid, set);
                run_budget(guesses, strategy, finalists, output, &_answers, &_valid, random_valid, budget.unwrap_or(100), depth, shortlist)
                    .unwrap_or_else(|error| {
                        eprintln!("Improve failed: {error}");
                        std::process::exit(1);
                    });
            } else {
                let minimum = minimum.unwrap_or(scrappy::MIN_TOTAL_TURNS_IMPROVEMENT);
                let depth = depth.unwrap_or(args.len() + 1);
                if output.is_some() || args.is_empty() || args.len() > 6 || depth < args.len() + 1 || depth > args.len() + 2
                    || !minimum.is_finite() || minimum < 0.0 {
                    usage();
                }
                let guesses = read_valid_guesses(args, &_valid, set);
                println!("{}", scrappy::improve(&guesses, &_answers, &_valid, random_valid, depth, minimum, shortlist));
            }
        }

        "best_all" => {
            // For a set of guesses, show how the last guess compares to the best choices for each cluster.
            let mut guesses = args.iter().map(|s| Word::new(s).unwrap()).collect::<Vec<Word>>();
            let next_guess = guesses.pop().unwrap();
            println!("{}", scrappy::recommended_strategy(&guesses, next_guess, &_answers, &_valid));
        }

        "best" => {
            // Pass a strategy path and a word in the cluster to explore
            // best ./data/v8.txt bobby
            // => SOARE, CLINT leave 16 options. DOUGH best, then (bobby, 5) -> BOOBY and (moody, 2) -> MOODY
            
            let strategy_path = args[0];
            let strategy_text = fs::read_to_string(&strategy_path).unwrap();
            let tree = WordleTree::parse(strategy_text.lines()).unwrap();
            let mut player = tree_player::TreePlayer::new(&tree);

            let answers_left = player.cluster(w(args[1]), &_answers, 6);
            println!("For ({}, {})", answers_left[0], answers_left.len());

            for (i, answer) in answers_left.iter().enumerate() {
                if i > 0 { print!(", ");}
                print!("{}", answer);
            }
            println!();

            let clubs = Clubs::new(&answers_left, &_valid); 
            let within = clubs.all_vector();

            let mut choices = std::collections::HashMap::new();
            let best = clubs.count_best_turns(within, &mut choices);

            let mut sentinel = WordleTree::new_sentinel();
            clubs.best_strategy(within, &choices, true, &mut sentinel);
            let mut tree = sentinel.take_first_child().unwrap();
            tree.outer_total_turns = best as f64;

            println!();
            println!("{}", tree.to_string());
        }

        "assess" => {
            // Convert args to comma delimited
            let strategy_path = args[0];
            let args = args[1..].iter().map(|s| s.to_string()).collect::<Vec<String>>();
            let guesses = args.join(",");

            let result = assess_inner(Some(&guesses), &_valid, &_answers, &strategy_path);
            match result {
                Ok(result) => println!("{}", result),
                Err(e) => println!("{}", e),
            }
        }

        "simulate" => {
            // Simulate games using a specific strategy tree file.
            // The files can be generated, manually created, or generated and then edited to craft a specific strategy.
            
            // Simulate can try all answers, a specific set of games, a single answer, or all words in a given cluster.
            // Simulating for a set of games estimates how different strategies would've done in a real life sequence of time.
            // Simulating for one answer shows average turns over many plays when random guesses are involved in the game.
            // Simulating for a cluster shows how the strategy performs in a particular cluster (and whether the "total turns" computed for it by build is accurate)
            const USAGE: &str = "Usage: wordle_v2 simulate <game_count> <tree_file_path> [--games <answers_file_path> | --answer <single_answer> | --cluster <target_word> <at_turn>]? [--total]";
            if args.len() < 2 {
                println!("Not enough arguments.\n{}", USAGE);
                return;
            }

            let game_count = args[0].parse::<usize>().unwrap();
            let print = game_count < 100;
            args = &args[1..];

            let strategy_path = args[0];
            args = &args[1..];
            let strategy_text = fs::read_to_string(&strategy_path).unwrap();
            let tree = WordleTree::parse(strategy_text.lines()).unwrap();
            let mut player = tree_player::TreePlayer::new(&tree);

            let mut game_answers = None;
            let mut show_average_turns = true;
            while args.len() > 0 {
                if args[0] == "--games" {
                    game_answers = Some(Word::parse_file(Path::new(args[1])));
                    args = &args[2..];
                } else if args[0] == "--answer" {
                    game_answers = Some(vec![Word::new(args[1]).unwrap()]);
                    args = &args[2..];
                } else if args[0] == "--cluster" {
                    let target_word = Word::new(args[1]).unwrap();
                    let at_turn = args[2].parse::<usize>().unwrap();
                    args = &args[3..];

                    let mut cluster = player.cluster(target_word, &_answers, at_turn);
                    cluster.sort();
                    game_answers = Some(cluster);

                    player.clear_play_stats();
                } else if args[0] == "--total" {
                    show_average_turns = false;
                    args = &args[1..];
                } else {
                    println!("Unrecognized argument '{}', {}", args[0], USAGE);
                    return;
                }
            }

            let game_answers = if let Some(game_answers) = &game_answers { &game_answers } else { &_answers };
            let answer_count = game_answers.len();
            let answer_description = if answer_count <= 10 { format!("{{{}}}", game_answers.iter().map(|w| w.to_string()).collect::<Vec<String>>().join(", ")) } else { format!("({}, {})", game_answers.first().unwrap(), answer_count) };

            println!("Simulating {game_count} games for {strategy_path} in {answer_description}:");
            let average_turns = check::simulate(&_answers, &game_answers, &Vec::new(), game_count, &mut |g, t, a| player.choose(g, t, a), print);

            let mut options = WordleTreeToStringOptions::default();
            options.show_average_turns = show_average_turns;
            options.show_zero_turn_paths = true;
            options.always_show_identifiers = true;
            options.show_original_turns = false;
            println!();
            println!("{}", player.to_string(game_answers.len(), &options));

            let total_turns = average_turns * answer_count as f64;
            println!();
            println!("{total_turns:.0} ({average_turns:.3})");
        }

        "build" => {
            let strategy = args[0].to_ascii_lowercase();
            let guesses = args[1..].iter().map(|s| Word::new(s).unwrap()).collect::<Vec<Word>>();
            let tree = wordle_tree::builders::build(&strategy, &_answers, &guesses);

            let options = WordleTreeToStringOptions::default();
            //options.show_average_turns = true;

            let mut output = String::new();
            tree.add_to_string(&options, 0, &mut output);
            println!("{}", output);
        }

        "analyze" => {
            let guesses_and_responses = read_guesses_and_responses(args);
            let guesses_and_responses = analyze::parse_into_guesses_and_responses(guesses_and_responses);
            analyze::analyze(&_answers, &_valid, guesses_and_responses);
        }

        "expected" => {
            let strategy_path = args[0];
            let strategy_text = fs::read_to_string(&strategy_path).unwrap();
            let tree = WordleTree::parse(strategy_text.lines()).unwrap();
            let mut player = tree_player::TreePlayer::new(&tree);

            // Pass &_valid as last argument to test random guessing of any valid word (vs only valid answers)
            let result = single_use::expected(&mut player, &_answers, &_answers);
            let mut game_sum = 0f64;
            let mut turn_sum = 0f64;

            for index in 0..result.len() {
                println!("{}: {:.2}", index, result[index]);
                game_sum += result[index];
                turn_sum += result[index] * (index as f64);
            }

            println!("{:.1} turns / {:.0} games = {:.3} avg", turn_sum, game_sum, (turn_sum / game_sum));
        }

        "stats" => {
            let guesses_and_responses = read_guesses_and_responses(args);
            let guesses_and_responses = analyze::parse_into_guesses_and_responses(guesses_and_responses);
            analyze::stats(&_answers, &_valid, guesses_and_responses);
        }

        "score" => {
            if args.len() < 2 {
                eprintln!("Usage: wordle score [random-valid|random-answers|predicted] <startingGuesses>...");
                std::process::exit(1);
            }

            let mode = args[0];
            args = &args[1..];

            let scoring = parse_scoring(mode).unwrap_or_else(|| {
                eprintln!("Unknown scoring mode '{mode}'. Choose random-valid, random-answers or predicted.");
                std::process::exit(1);
            });

            let guesses = read_valid_guesses(args, &_valid, set);
            let score = rank::score_opening(&_answers, &_valid, &guesses, scoring);
            let count = _answers.len() as f64;
            println!("{guesses:?} ({mode}, {} answers)", _answers.len());
            println!("Turns: {:.2} ({:.4} average)", score.turns, score.turns / count);
            println!("Letters found: {} ({:.4} average)", score.letters_found, score.letters_found as f64 / count);
        }

        "search" => {
            fn usage() -> ! {
                eprintln!("Usage: wordle search [random-valid|random-answers|predicted] [--threads N] [--checkpoint PATH] [--after WORD] [--cutoff N] [--ratio R] <count> <startingGuesses>...");
                eprintln!("Defaults to random-valid and available CPUs. Repeat the command to resume a checkpoint.");
                eprintln!("--after is inclusive. --cutoff and --ratio (0-1, per unit for multi-word searches) are heuristic and can miss winners.");
                std::process::exit(1);
            }

            let mut options = search::Options::default();
            if let Some(scoring) = args.first().and_then(|mode| parse_scoring(mode)) {
                options.scoring = scoring;
                args = &args[1..];
            }
            while let Some(option) = args.first().filter(|s| s.starts_with("--")) {
                if args.len() < 2 { usage(); }
                match *option {
                    "--threads" => options.threads = args[1].parse().unwrap_or_else(|_| usage()),
                    "--checkpoint" => options.checkpoint = Some(Path::new(args[1])),
                    "--cutoff" => options.cutoff = args[1].parse().unwrap_or_else(|_| usage()),
                    "--ratio" => options.ratio = args[1].parse().unwrap_or_else(|_| usage()),
                    "--after" => options.after = Some(Word::new(args[1]).unwrap_or_else(|| usage())),
                    _ => usage(),
                }
                args = &args[2..];
            }
            let count = args.first().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage());
            let initial = read_valid_guesses(&args[1..], &_valid, set);
            let best = search::find_best(&_answers, &_valid, &initial, count, &options).unwrap_or_else(|error| {
                eprintln!("Search failed: {error}");
                std::process::exit(1);
            });

            println!("Top {} (best first):", best.len());
            for opening in best {
                let mut clusters = std::collections::HashMap::new();
                let remaining = _answers.iter().copied().filter(|w| !opening.guesses.contains(w)).collect();
                rank::split_all(&remaining, &opening.guesses, response::ResponseSet::new(), &mut clusters);
                let cv = cluster_vector::ClusterVector::from_map(&clusters);
                let score = opening.score;
                println!("{:.4} turns ({:.5} avg), {} letters: {:?} {cv}", score.turns, score.turns / _answers.len() as f64,
                    score.letters_found, opening.guesses);
            }
        }

        "orders" => {
            // Show the possible letter orderings given known letters.
            // Pass letter+position pairs. Uppercase for green letters, lowercase for yellow.
            // v2 orders l2 i3 n4 o2

            // Note: No way to indicate two copies of a letter which are both yellow in this implementation.

            let orders = LetterOrders::parse(args).unwrap().show();
            for word in orders.iter() {
                println!("{}", word);
            }

            println!();
            println!("{} orders", orders.len());
        }

        "explain_hybrid" => {
            // For the guesses, show how perfect hybrid play would go.
            // After each guess, if there are 1-2 words left, guess from them. Otherwise, use next standard guess.
            // Show how many words are guessed directly after each standard guess and the total turns for the strategy across all possible answers.
            let guesses = args.iter().map(|s| Word::new(s).unwrap()).collect::<Vec<Word>>();
            analyze::explain_hybrid(_answers.clone(), guesses);
        }

        "score_answers" => {
            let results = single_use::score_answers_by_turns(&_answers, &_valid);
            for (score, answer, cv) in results.iter() {
                println!("{}: {}  {}", score, answer, cv.to_string());
            }
        }

        "score_guesses" => {
            let results = single_use::score_guesses_by_responses(&_answers, &_valid);
            for (_score, guess) in results[0..500].iter() {
                //println!("{}: {}", guess, score);
                println!("{}", guess);
            }
        }

        "neighbors" => {
            let neighbors = single_use::letter_neighbors(&_answers, 0..6);
            println!("BEFORE");
            println!("{}", single_use::print_letter_neighbors(&neighbors, NeighborSide::Before));

            println!();
            println!("AFTER");
            println!("{}", single_use::print_letter_neighbors(&neighbors, NeighborSide::After));
        }

        "consonant_pairs" => {
            let pairs = single_use::consonant_pairs(&_answers);
            println!("CONSONANT PAIRS");
            println!("{}", single_use::print_consonant_pairs(&pairs));
        }

        "answer_stats" => {
            let counts = single_use::letter_frequency(&_answers);
            single_use::letter_first_odds(&counts);
            single_use::repeat_letter_odds(&_answers);
        }

        "perf" => {
            let mut count = 0;

            for guess in _valid.iter() {
                for answer in _answers.iter() {
                    let _resp = Response::score(*guess, *answer);
                    count += 1;
                }
            }

            println!("{} score iterations", count);
        }

        "setup" => {
            // One-Time Work
            single_use::merge_answers_into_guesses("data/2315");
            single_use::merge_answers_into_guesses("data/2309");
        }

        "worst" => {
            let results = single_use::worst_guesses(&_answers, &_valid);
            for (count, word) in results {
                println!("{count} {word}");
            }
        }

        _ => {
            println!("Unknown mode: {}", mode);
        }
    }

    let duration: f64 = start.elapsed().as_secs_f64();
    eprintln!(" -> {duration:.3} sec");
}

fn run_budget(guesses: Vec<Word>, strategy: Option<&str>, finalists: Option<&str>, output: Option<&str>,
    answers: &Vec<Word>, valid: &Vec<Word>, random_valid: bool, budget: usize, depth: Option<usize>, shortlist: usize) -> Result<(), String> {
    use scrappy::budget;
    use std::io::Write;

    if let Some(path) = output {
        if Path::new(path).exists() { return Err(format!("{path} already exists. Choose a new output file.")); }
    }
    let read = |path| fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    let mut tree = None;
    let mut openings = Vec::new();
    if let Some(path) = strategy {
        let text = read(path)?;
        if text.trim().is_empty() { return Err("Empty strategy.".into()); }
        let input = WordleTree::parse(text.lines())?;
        openings.push(budget::opening(&input));
        tree = Some(input);
    } else if let Some(path) = finalists {
        for line in read(path)?.lines() {
            if line.trim().is_empty() || line.starts_with("Top ") { continue; }
            let (_, rest) = line.split_once('[').ok_or_else(|| format!("Expected search output: {line}"))?;
            let (words, _) = rest.split_once(']').ok_or_else(|| format!("Expected search output: {line}"))?;
            openings.push(wv_safe(words)?);
        }
    } else {
        openings.push(guesses);
    }
    if openings.is_empty() { return Err("No openings to compare.".into()); }
    let mode = if random_valid { "random-valid" } else { "random-answers" };
    eprintln!("Optimizing {mode} with at most {budget} exceptions. Comparing the standard, existing rules and the best single change per situation.");
    if shortlist > 0 { eprintln!("Shortlisting {shortlist} guesses above 256 matching words."); }
    let mut results = Vec::new();
    for opening in openings {
        let max_turn = depth.unwrap_or(opening.len() + 2);
        if opening.is_empty() || opening.iter().any(|w| !valid.contains(w)) {
            return Err(format!("Expected a valid fixed opening, got {opening:?}."));
        }
        if max_turn < opening.len() || max_turn > opening.len() + 2 {
            return Err("Use --depth from the opening length through two more turns.".into());
        }
        eprintln!("Evaluating {opening:?} through turn {max_turn}...");
        let plan = budget::optimize(&opening, tree.take(), answers, valid, random_valid, budget, max_turn, shortlist)?;
        results.push((opening, plan));
    }
    results.sort_by(|(a, l), (b, r)| l.score.turns.total_cmp(&r.score.turns)
        .then_with(|| r.score.letters_found.cmp(&l.score.letters_found)).then_with(|| a.cmp(b)));
    if results.len() > 1 {
        println!("Budgeted openings (best first)");
        for (opening, plan) in &results {
            println!("{:.4} turns ({:.5} avg), {} letters: {opening:?}", plan.score.turns, plan.score.turns / answers.len() as f64, plan.score.letters_found);
        }
    }
    let winner = &results[0].1;
    println!("{}", winner.report);
    if let Some(path) = output {
        let mut file = fs::File::create_new(path).map_err(|e| format!("{path}: {e}"))?;
        file.write_all(winner.strategy.as_bytes()).map_err(|e| e.to_string())?;
        eprintln!("Wrote {path}");
    }
    Ok(())
}

fn parse_scoring(mode: &str) -> Option<rank::Scoring> {
    match mode {
        "random-valid" => Some(rank::Scoring::RandomValid),
        "random-answers" => Some(rank::Scoring::RandomAnswers),
        "predicted" => Some(rank::Scoring::Predicted),
        _ => None,
    }
}

fn read_valid_guesses(args: &[&str], valid: &Vec<Word>, set: &str) -> Vec<Word> {
    let mut guesses = Vec::new();
    for arg in args {
        let Some(guess) = Word::new(arg).filter(|word| valid.contains(word)) else {
            eprintln!("'{arg}' is not a valid guess in {set}.");
            std::process::exit(1);
        };
        guesses.push(guess);
    }

    guesses
}

fn read_guesses_and_responses(args: &[&str]) -> Vec<String> {
    if args.len() > 0 {
        args.iter().map(|s| s.to_string()).collect::<Vec<String>>()
    } else {
        println!("Enter guesses ('soare') and responses ('gbbby') so far:");

        let mut entries = Vec::new();
        let lines = std::io::stdin().lines();
        for line in lines {
            let line = line.unwrap().trim().to_ascii_lowercase();
            if line.len() == 0 { break; }

            for part in line.split(' ') {
                entries.push(part.to_string());
            }
        }

        entries
    }
}

fn assess_inner(guesses: Option<&str>, valid: &Vec<Word>, answers: &Vec<Word>, strategy_path: &str) -> Result<String, String> {
    let simulate_game_count = 10000;

    let strategy_text = fs::read_to_string(&strategy_path).unwrap();
    let tree = WordleTree::parse(strategy_text.lines()).unwrap();
    let player = tree_player::TreePlayer::new(&tree);

    return check::assess_and_simulate(guesses, valid, answers, simulate_game_count, player);
}
