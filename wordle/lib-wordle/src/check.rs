use std::collections::{HashMap, HashSet};
use rand::seq::IndexedRandom;
use crate::{word::Word, response::{Response, Constraint}, rank, cluster_vector::ClusterVector, wv_safe, wordle_tree::tree_player::TreePlayer, clubs::Clubs, bit_vector_slice::BitVectorSlice};

/// Play games following 'strategy' given the answers left. When it doesn't choose or only one or two words
/// are left, guess randomly from the matching 'words', which must include the answers.
pub fn simulate(answers: &Vec<Word>, words: &Vec<Word>, game_answer_pool: &Vec<Word>, guesses: &Vec<Word>, game_count: usize, strategy: &mut dyn FnMut(&Vec<Word>, usize, &Vec<Word>) -> Option<Word>, print: bool) -> f64 {
    // Use a faster implementation if we're only considering one answer repeatedly
    if game_answer_pool.len() == 1 {
        return simulate_single(answers, words, game_answer_pool, game_answer_pool[0], game_count, strategy);
    }

    let mut rng = rand::rng();
    let mut total_turns = 0;

    for _game in 0..game_count {
        // Choose an answer
        let answer = if game_count < game_answer_pool.len() * 2 {
            *game_answer_pool.choose(&mut rng).unwrap()
        } else {
            game_answer_pool[_game % game_answer_pool.len()]
        };
        //let _a = answer.to_string();

        // Simulate the game
        let mut turn: usize = 0;
        let mut answers_left = answers.clone();
        let mut words_left = words.clone();
        let mut constraint = Constraint::new();
    
        if print {
            println!("=== {} ===", answer.to_string().to_ascii_uppercase());
        }
    
        loop {
            turn += 1;

            // Choose a guess
            let planned = strategy(guesses, turn, &answers_left).filter(|_| turn == 1 || !rank::guess_now(&words_left));
            let guess = planned.unwrap_or_else(|| *words_left.choose(&mut rng).unwrap());
            
            // Score
            let response = Response::score(guess, answer);
            constraint.add(guess, response);
    
            // Filter remaining answers
            answers_left.retain(|a| constraint.matches(*a) && Response::score(guess, *a) == response);
            words_left.retain(|a| constraint.matches(*a) && Response::score(guess, *a) == response);
            let count_left = answers_left.len();
    
            if print { 
                print!("{turn}) {guess}: {response} -> {count_left}");
                if count_left < 10 { 
                    println!("     {:?}", answers_left); 
                } else {
                    println!();
                }
            }
    
            if guess == answer || answers_left.len() == 0 { break; }
        }
    
        if print { println!(); }
        total_turns += turn;
    }

    let average_turns = (total_turns as f64) / (game_count as f64);
    let total_turns_est = average_turns * (answers.len() as f64);
    
    if print {
        println!("{total_turns} / {game_count} = {average_turns:.4} ({total_turns_est:.0}) turns per game.");
    }

    average_turns
}

/// Simulate a single game many times with the same strategy
pub fn simulate_single(answers: &Vec<Word>, words: &Vec<Word>, valid: &Vec<Word>, answer: Word, game_count: usize, strategy: &mut dyn FnMut(&Vec<Word>, usize, &Vec<Word>) -> Option<Word>) -> f64 {
    // Play the fixed strategy part of the game once
    let mut from_turn = 1;
    let mut from_answers = answers.clone();
    let mut from_words = words.clone();
    
    while let Some(guess) = strategy(valid, from_turn, &from_answers) {
        //let _guess_text = guess.to_string();

        if guess == answer {
            from_answers.clear();
            break;
        } else {
            // Score guess against answer
            let response = Response::score(guess, answer);
    
            // Filter remaining answers
            from_answers.retain(|a| Response::score(guess, *a) == response);
            from_words.retain(|a| Response::score(guess, *a) == response);
        }

        if from_answers.len() == 0 { break; }
        from_turn += 1;
        if rank::guess_now(&from_words) { break; }
    }

    // If planned guesses fully solve this game, return the turn count
    if from_answers.len() == 0 {
        return from_turn as f64;
    }

    let mut rng = rand::rng();
    let mut total_turns = 0;

    // Simulate the random part of each game
    for _game in 0..game_count {
        let mut turn: usize = from_turn - 1;
        let mut words_left = from_words.clone();
        let mut constraint = Constraint::new();
    
        loop {
            turn += 1;

            // Choose a guess
            let guess = *words_left.choose(&mut rng).unwrap();
            if guess == answer { break; }
            
            // Score
            let response = Response::score(guess, answer);
            constraint.add(guess, response);
    
            // Filter remaining answers
            words_left.retain(|a| constraint.matches(*a) && Response::score(guess, *a) == response);
    
            if words_left.len() == 0 { break; }
        }

        total_turns += turn;
    }

    (total_turns as f64) / (game_count as f64)
}

/// Find the exact average turns for the strategy to reach one answer, which must be in 'answers' and 'words'.
///  This is what 'simulate_single' estimates by playing many games.
pub fn expected_turns(player: &mut TreePlayer, answer: Word, answers: &Vec<Word>, words: &Vec<Word>) -> f64 {
    let mut answers_left = answers.clone();
    let mut words_left = words.clone();
    let mut turn = 1;

    // Follow the strategy until it's time to guess
    while let Some(guess) = player.choose(&Vec::new(), turn, &answers_left) {
        if guess == answer { return turn as f64; }

        let response = Response::score(guess, answer);
        answers_left.retain(|a| Response::score(guess, *a) == response);
        words_left.retain(|a| Response::score(guess, *a) == response);

        turn += 1;
        if rank::guess_now(&words_left) { break; }
    }

    (turn - 1) as f64 + rank::random_turns_for(&words_left, &HashSet::from([answer]), &mut HashMap::new())
}

pub fn get_strategy(name: &str) -> fn(&Vec<Word>, usize, &Vec<Word>) -> Option<Word> {
    match name {
        "random"         => choose_standard,
        "hybrid_random"  => hybrid_random,
        "hybrid_best"    => hybrid_best,
        "pessimistic"    => choose_best_pessimistic,
        "predicted"      => choose_best_predicted,
        _ => panic!("Strategy '{}' not found.", name)
    }
}

// Use all standard guesses, then guess randomly
pub fn choose_standard(guesses: &Vec<Word>, turn: usize, _answers_left: &Vec<Word>) -> Option<Word> {
    guesses.get(turn - 1).copied()
}

// Guess whenever three or fewer options, otherwise standard guesses until gone
pub fn hybrid_random(guesses: &Vec<Word>, turn: usize, answers_left: &Vec<Word>) -> Option<Word> {
    if answers_left.len() < 4 { None } else { guesses.get(turn - 1).copied() }
}

// Use two standard guesses, then guess clusters < 4, then other standards, then guess
pub fn hybrid_best(guesses: &Vec<Word>, turn: usize, answers_left: &Vec<Word>) -> Option<Word> {
    let left = answers_left.len();

    /*if guesses.len() > turn {
        guesses.get(turn - 1).copied()
    } else*/ if left <= 2 {
        None
    } else if left <= 3 {
        choose_best_pessimistic(&Vec::new(), turn, answers_left)
    } else if guesses.len() >= turn {
        guesses.get(turn - 1).copied()
    } else {
        //choose_best_pessimistic(&Vec::new(), turn, answers_left)
        None
    }
}

// Use all standard guesses, then the best in-cluster given a ranking function
pub fn choose_best(guesses: &Vec<Word>, turn: usize, answers_left: &Vec<Word>, ranker: fn(&HashMap<Response, Vec<Word>>) -> usize) -> Option<Word> {
    if let Some(next) = guesses.get(turn - 1) {
        return Some(*next);
    } else if answers_left.len() <= 2 {
        None
    } else {
        let mut map = HashMap::new();
        let mut best: Option<(usize, Word)> = None;
        let mut worst: Option<(usize, Word)> = None;
        //let _cluster = format!("{answers_left:?}");

        for option in answers_left {
            rank::split(answers_left, *option, &mut map);
            let score = ranker(&map);

            if let Some(best_set) = &best {
                if score < best_set.0 {
                    best = Some((score, *option));
                }
            } else {
                best = Some((score, *option));
            }

            if let Some(worst_set) = &worst {
                if score > worst_set.0 {
                    worst = Some((score, *option));
                }
            } else {
                worst = Some((score, *option));
            }
        }

        if worst.unwrap().0 > best.unwrap().0 {
            //let _choice = best.unwrap().1.to_string();
            return Some(best.unwrap().1);
        } else {
            return None;
        }
        //return best.map(|b| b.1);
    }
}

pub fn choose_best_pessimistic(guesses: &Vec<Word>, turn: usize, answers_left: &Vec<Word>) -> Option<Word> {
    choose_best(guesses, turn, answers_left, rank::total_turns_pessimistic_map)
}

pub fn choose_best_predicted(guesses: &Vec<Word>, turn: usize, answers_left: &Vec<Word>) -> Option<Word> {
    choose_best(guesses, turn, answers_left, rank::total_turns_predicted_map)
}

/// Assess a game, then simulate it with the strategy. Guess randomly from 'words', which must include the answers.
pub fn assess_and_simulate(guesses: Option<&str>, valid: &Vec<Word>, answers: &Vec<Word>, words: &Vec<Word>, simulate_game_count: usize, mut player: TreePlayer) -> Result<String, String> {
    let mut output = String::new();

    let guesses = guesses.ok_or("Must provide guesses")?;
    let guesses = wv_safe(&guesses)?;
    let answer = *guesses.last().ok_or("Must have one or more guesses")?;
    let mut answers_to_use = answers.clone();
    let mut words_to_use = words.clone();

    if !answers.contains(&answer) {
        answers_to_use.push(answer);
        output += &format!("WARNING: {answer} isn't an original Wordle answer.\n\n");
    }

    if !words.contains(&answer) { words_to_use.push(answer); }

    let simulate_answers = vec![answer];
    let turns = simulate(&answers_to_use, &words_to_use, &simulate_answers, &Vec::new(), simulate_game_count, &mut |g, t, a| player.choose(g, t, a), false);

    output += &assess(answer, guesses, valid, answers_to_use, words_to_use, &mut player);

    output += "\n\n";
    output += &format!("=> {turns:.3} avg turns ({answer} x{simulate_game_count})\n\n");
    output += "* = best in-cluster guesses\n";
    output += "n = non-obscure non-answer\n";
    output += "x = best out-of-cluster guess\n";
    output += "s = strategy guess\n";
    output += "> = actual guess\n";

    Ok(output)
}

/// Assess a Game.
///  PURPOSE: Show how play compared to optimal choices.
///   - Did I pivot to guessing at the right turn?
///   - Did I identify all possible answers properly?
///   - Was the guess optimal? Was the standard one optimal?
/// 
///  OUTPUT:
///  - Show each guess, response, and remaining answer count (and how many other non-obscure words also match, if any).
///  - If few enough answers are left, ...
///     - Show each answer with expected total turns if chosen and clusters.
///     - Sort with the best choices last.
///     - Ties for best marked with '*'.
///     - Next move (if in cluster) marked with '>'.
/// 
///  - Empty line between in-cluster options and any others shown.
///  - If very few answers are left, show the other non-obscure words left marked with 'n', best choices last.
///  - Show up to five optimal out-of-cluster guesses, most letters found first.
///  - Show next standard guess marked with 's', unless there are few enough words left to guess.
///  - Show actual next guess marked with '>'.
pub fn assess(answer: Word, guesses: Vec<Word>, valid: &Vec<Word>, mut answers_left: Vec<Word>, mut words_left: Vec<Word>, player: &mut TreePlayer) -> String {
    let mut result = String::new();
    let mut turns = 0;

    result += &format!("=== {} ===", answer.to_string().to_ascii_uppercase());

    // Reset TreePlayer to start of game (it needs to know where in the tree to search)
    player.choose(&guesses, 1, &answers_left);

    for (i, guess) in guesses.iter().enumerate() {
        let _g = guess.to_string();
        turns += 1;
        
        // Score the guess
        let response = Response::score(*guess, answer);

        // Filter remaining answers
        answers_left.retain(|a| Response::score(*guess, *a) == response);
        words_left.retain(|a| Response::score(*guess, *a) == response);
        let count_left = answers_left.len();

        // Show turn #, guess, response, and answer count left
        result += &format!("\n{turns}) {guess}: {response} -> {count_left}");
        if words_left.len() > count_left { result += &format!(" (+{} non-obscure)", words_left.len() - count_left); }
        result.push('\n');

        // Stop here if we solved it
        if *guess == answer { break; }

        // If there are few enough answers left, list and analyze them
        if let Some(next_guess) = guesses.get(i + 1) {
            let mut need_newline = false;
            let strategy_next = player.choose(&guesses, turns + 1, &answers_left).filter(|_| !rank::guess_now(&words_left));

            if count_left < 40 {
                let letters_found = |option: &(f64, Word, ClusterVector)| {
                    answers_left.iter().map(|answer| Response::score(option.1, *answer).known_count()).sum::<u8>()
                };

                // Sort by average turns descending, then letters found ascending (best last).
                let mut ranked = rank_all_cluster(&answers_left, &answers_left, &words_left);
                ranked.sort_by(|l, r| r.0.total_cmp(&l.0).then_with(|| letters_found(l).cmp(&letters_found(r))));
                let best_score = ranked.last().unwrap().0;

                // Since we're showing in-cluster options, make sure to add a newline before other choices
                need_newline = true;

                // Write all in-cluster words with expected total game turns if chosen.
                for (score, choice, cv) in ranked.iter() {
                    let mut mark = String::new();
                    if *score == best_score { mark.push('*'); }
                    result += &format!("{:>5} {}  {:.2}  {}\n", mark, choice, (turns as f64) + 1.0 + score, cv.to_string());
                }

                // With very few answers left, also show the non-obscure words left which aren't answers.
                if count_left <= 8 {
                    let others = words_left.iter().copied().filter(|word| !answers_left.contains(word)).collect::<Vec<_>>();
                    let mut ranked = rank_all_cluster(&others, &answers_left, &words_left);
                    ranked.sort_by(|l, r| r.0.total_cmp(&l.0).then_with(|| letters_found(l).cmp(&letters_found(r))));

                    if !ranked.is_empty() { result += "\n"; }
                    for (score, choice, cv) in ranked.iter() {
                        result += &format!("{:>5} {}  {:.2}  {}\n", "n", choice, (turns as f64) + 1.0 + score, cv.to_string());
                    }
                }

                // If no in-cluster guess is ideal, also show the best possible guess from all valid words
                // (An ideal in-cluster guess will have a "turns left" under 1.0; zero when it's the answer and one for everything else.)
                // (An ideal out-of-cluster guess has a best turns left of 1.0, so if the in-cluster best is one, out-of-cluster won't be better.)
                if best_score >= 1.0 {
                    // Prefer guesses that find more letters among ties for best turns.
                    let mut valid_scored = rank_all_cluster(valid, &answers_left, &words_left);
                    let best_valid_score = valid_scored.last().map_or(best_score, |option| option.0.min(best_score));
                    valid_scored.retain(|option| option.0 == best_valid_score && !answers_left.contains(&option.1));
                    valid_scored.sort_by_cached_key(letters_found);

                    for option in valid_scored.iter().rev().take(5) {
                        if need_newline { need_newline = false; result += "\n"; }
                        result += &format!("{:>5} {}  {:.2}  {}\n", "x", option.1, (turns as f64) + 1.0 + option.0, &option.2.to_string());
                    }
                }
            }

            // Show the outcome for the next strategy guess, if there is one
            if let Some(next_standard) = strategy_next {
                if need_newline { need_newline = false; result += "\n"; }
                let (score, choice, cv) = rank_cluster(next_standard, &answers_left, &words_left);
                result += &format!("{:>5} {}  {:.2}  {}\n", "s", choice, (turns as f64) + 1.0 + score, cv.to_string());
            }

            // Show the outcome for the actual next guess made
            if need_newline { /*need_newline = false;*/ result += "\n"; }
            let (score, choice, cv) = rank_cluster(*next_guess, &answers_left, &words_left);
            result += &format!("{:>5} {}  {:.2}  {}\n", ">", choice, (turns as f64) + 1.0 + score, cv.to_string());
        }
    }

    result
}

/// Find the average turns after a guess, playing randomly from the matching words. Only the answers count.
fn rank_cluster(guess: Word, answers: &Vec<Word>, words: &Vec<Word>) -> (f64, Word, ClusterVector) {
    let mut map = HashMap::new();
    rank::split(answers, guess, &mut map);

    let _g = guess.to_string();
    let cv = ClusterVector::from_map(&map);

    let actual: HashSet<Word> = answers.iter().copied().collect();
    let mut cache = HashMap::new();
    rank::split(words, guess, &mut map);
    let score = map.values().map(|cluster| rank::random_turns_for(cluster, &actual, &mut cache)).sum::<f64>();
    let average_turns = score / (answers.len() as f64);
    
    (average_turns, guess, cv)
}

fn rank_all_cluster(guess_options: &Vec<Word>, answers: &Vec<Word>, words: &Vec<Word>) -> Vec<(f64, Word, ClusterVector)> {
    let mut result;

    if words.len() > BitVectorSlice::CAPACITY {
        result = guess_options.iter().map(|a| rank_cluster(*a, answers, words)).collect::<Vec<_>>();
    } else {
        result = Vec::new();

        let clubs = Clubs::new(words, words);
        let within = clubs.all_vector();
        let mut mask = BitVectorSlice::new();
        for (i, word) in words.iter().enumerate() {
            if answers.contains(word) { mask.add(i); }
        }

        let mut cache = HashMap::new();

        for guess in guess_options {
            let total_turns = clubs.count_random_turns_after_for(within, mask, *guess, &mut cache);
            let average_turns = ((total_turns as f64) / (answers.len() as f64)) - 1.0;
            let cv = clubs.cluster_vector(mask, *guess);
            result.push((average_turns, *guess, cv));
        }
    }

    result.sort_by(|l, r| r.0.total_cmp(&l.0));
    result
}

// fn best(guess_options: &Vec<Word>, cluster: &Vec<Word>) -> (f64, Word, ClusterVector) {
//     rank_all_cluster(guess_options, cluster).last().unwrap().clone()
// }

#[cfg(test)]
mod tests {
    use crate::{cluster_vector::ClusterVector, word::Word, wordle_tree};

    fn rank_one(guess: Word, answers: &Vec<Word>) -> (f64, Word, ClusterVector) {
        super::rank_cluster(guess, answers, answers)
    }

    #[test]
    fn rank_cluster() {
        let mut rank;
        
        rank = rank_one(w("sheck"), &vec![w("crane"), w("crack"), w("crash"), w("crost"), w("crunk")]);
        assert_eq!(rank.0, 1.0); // (1 + 1 + 1 + 1 + 1) / 5

        rank = rank_one(w("crane"), &vec![w("crane"), w("crack"), w("crash"), w("crost"), w("crunk")]);
        assert_eq!(rank.0, 1.0); // (0 + 1 + 1 + 3) / 5

        rank = rank_one(w("crane"), &vec![w("xxxxx"), w("yyyyy"), w("zzzzz")]);
        assert_eq!(rank.0, 2.0); // (1 + 2 + 3) / 3

        rank = rank_one(w("crane"), &vec![w("wwwww"), w("xxxxx"), w("yyyyy"), w("zzzzz")]);
        assert_eq!(rank.0, 2.5); // (1 + 2 + 3 + 4) / 4

        rank = rank_one(w("xxxxx"), &vec![w("crane"), w("crash"), w("crack")]);
        assert_eq!(rank.0, 2.0); // (1 + 2 + 3) / 3
    }

    #[test]
    fn assess() {
        let answers = vec![w("crane"), w("crack"), w("crash"), w("crost"), w("crunk"), w("dowry"), w("sheck")]; //Word::parse_file(Path::new("data/2315/answers.txt"));
        let valid = answers.clone();

        let standard = vec![w("crane"), w("spilt"), w("dumbo")];
        let tree = wordle_tree::builders::build("standard", &answers, &standard);
        let mut player = wordle_tree::tree_player::TreePlayer::new(&tree);

        let mut result;

        // One possible, found on first try: Heading and victory turn
        result = super::assess(w("crane"), vec![w("crane")], &valid, answers.clone(), answers.clone(), &mut player);
        assert_eq!(result, 
"=== CRANE ===
1) crane: 🟩🟩🟩🟩🟩 -> 1
");

        // Two possible, standard guess, then non-standard guess: 
        //  - Show each option with expected turns (2 or 3 -> 2.50)
        //  - If next guess is standard guess, show only once as '>'
        //  - With one or two options left, guess instead of playing the next standard
        result = super::assess(w("crash"), vec![w("crane"), w("spilt"), w("crash")], &valid, answers.clone(), answers.clone(), &mut player);
        assert_eq!(result,
"=== CRASH ===
1) crane: 🟩🟩🟩⬛⬛ -> 2
    * crack  2.50  [1]
    * crash  2.50  [1]

    > spilt  3.00  [2]

2) spilt: 🟨⬛⬛⬛⬛ -> 1
    * crash  3.00  

    > crash  3.00  

3) crash: 🟩🟩🟩🟩🟩 -> 1
");

        // Better out-of-cluster guess
        //  - Show higher expected from any in-cluster guess
        //  - Show out-of-cluster guess with 'x'
        let answers = vec![w("wwwww"), w("xxxxx"), w("yyyyy"), w("zzzzz")];
        result = super::assess(w("yyyyy"), vec![w("crane"), w("spilt"), w("waxys"), w("yyyyy")], &vec![w("waxys")], answers.clone(), answers, &mut player);
        assert_eq!(result,
"=== YYYYY ===
1) crane: ⬛⬛⬛⬛⬛ -> 4
    * wwwww  3.50  [0, 0, 1]
    * xxxxx  3.50  [0, 0, 1]
    * yyyyy  3.50  [0, 0, 1]
    * zzzzz  3.50  [0, 0, 1]

    x waxys  3.00  [4]
    s spilt  4.50  [0, 0, 0, 1]
    > spilt  4.50  [0, 0, 0, 1]

2) spilt: ⬛⬛⬛⬛⬛ -> 4
    * wwwww  4.50  [0, 0, 1]
    * xxxxx  4.50  [0, 0, 1]
    * yyyyy  4.50  [0, 0, 1]
    * zzzzz  4.50  [0, 0, 1]

    x waxys  4.00  [4]
    s dumbo  5.50  [0, 0, 0, 1]
    > waxys  4.00  [4]

3) waxys: ⬛⬛⬛🟩⬛ -> 1
    * yyyyy  4.00  

    > yyyyy  4.00  

4) yyyyy: 🟩🟩🟩🟩🟩 -> 1
");

        // Among in-cluster ties, show the guess finding the most letters last.
        let answers = vec![w("crane"), w("crank"), w("caper")];
        result = super::assess(w("crane"), vec![w("boost"), w("crane")], &valid, answers.clone(), answers, &mut player);
        assert!(result.contains("    * crank  2.67  [2]\n    * caper  2.67  [2]\n    * crane  2.67  [2]"));

        // Show only the five best out-of-cluster ties, most letters found first.
        let answers = vec![w("squad"), w("sappy"), w("sassy"), w("savvy")];
        let valid = vec![w("spays"), w("waspy"), w("vasty"), w("paysd"), w("paspy"), w("wispy"), w("sappy")];
        result = super::assess(w("sappy"), vec![w("soare"), w("sappy")], &valid, answers.clone(), answers, &mut player);
        let options = result.lines().filter_map(|line| line.strip_prefix("    x ")).map(|line| &line[..5]).collect::<Vec<_>>();
        assert_eq!(options, vec!["paspy", "paysd", "spays", "vasty", "waspy"]);

    }

    #[test]
    fn assess_with_other_words() {
        let answers = vec![w("digit"), w("fight"), w("might")];
        let words = vec![w("bight"), w("digit"), w("dixit"), w("fight"), w("might")];
        let tree = wordle_tree::builders::build("standard", &answers, &vec![w("soare"), w("clint")]);
        let mut player = wordle_tree::tree_player::TreePlayer::new(&tree);

        // Show both counts. DIXIT and BIGHT can be random guesses, but only answers count toward the average.
        let result = super::assess(w("fight"), vec![w("soare"), w("fight")], &words, answers, words.clone(), &mut player);
        assert!(result.contains("-> 3 (+2 non-obscure)\n"));

        // List the other words between the answers and the out-of-cluster guesses, best last.
        assert!(result.contains("    * might  2.83  [2]\n\n    n dixit  3.67  [1, 1]\n    n bight  3.33  [1, 1]\n\n"));

        // MIGHT leaves DIGIT alone (1 turn) and BIGHT or FIGHT (1.5 turns), so 1 + 1 + 2.5 / 3 turns.
        assert!(result.contains("might  2.83  [2]"));
    }

    fn w(text: &str) -> Word {
        Word::new(text).unwrap()
    }
}