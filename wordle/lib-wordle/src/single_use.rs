use crate::{cluster_vector::ClusterVector, rank, response::{self, Constraint, Response}, word::Word, wordle_tree::tree_player::TreePlayer};
use num_format::{Locale, ToFormattedString};
use std::{fs, path::Path, collections::HashMap, ops::Range};

/// One-Time: Merge answers and Guesses to emit 'Valid.txt'
pub fn merge_answers_into_guesses(base_folder: &str) -> () {
    let answers_path = format!("{}/{}", base_folder, "answers.txt");
    let answers = Word::parse_file(Path::new(&answers_path));

    let guesses_path = format!("{}/{}", base_folder, "guesses.txt");
    let guesses = Word::parse_file(&Path::new(&guesses_path));

    // Merge and sort answers and guesses
    let mut merged: Vec<String> = answers
        .iter()
        .chain(guesses.iter())
        .cloned()
        .map(|w| w.to_string())
        .collect();
    merged.sort();

    // Write merged 'valid.txt'
    let valid_path = format!("{}/{}", base_folder, "valid.txt");
    let contents = merged.join("\n");
    fs::write(&valid_path, contents).expect(&format!("Unable to write merged '{}'", &valid_path));

    let answers_count = answers.len().to_formatted_string(&Locale::en);
    let guesses_count = guesses.len().to_formatted_string(&Locale::en);
    println!("Merged {answers_count} answers with {guesses_count} guesses.");
}

#[derive(Copy, Clone)]
pub struct LetterNeighbors {
    letter: u8,
    count: u16,
    after: [u16; 26],
    before: [u16; 26]
}

impl LetterNeighbors {
    pub fn new() -> LetterNeighbors {
        LetterNeighbors {
            letter: 0,
            count: 0,
            after: [0; 26],
            before: [0; 26]
        }
    }
}

/// Show which letters appear right before or after each given letter across answers.
pub fn letter_neighbors(answers: &Vec<Word>, position_range: Range<usize>) -> [LetterNeighbors; 26] {
    let mut results = [LetterNeighbors::new(); 26];

    for (i, neighbors) in results.iter_mut().enumerate() {
        neighbors.letter = i as u8;
    }

    // Count occurrences of each letter (total and per position)
    for answer in answers.iter() {
        let mut last = 0;

        for (i, letter_index) in answer.iter_index().enumerate() {
            if position_range.contains(&i) {
                results[letter_index as usize].count += 1;
            }

            if i > 0 {
                // Add 'last' before this letter
                if position_range.contains(&i) {
                    results[letter_index as usize].before[last as usize] += 1;
                }

                // Add this letter after 'last'
                if position_range.contains(&(i - 1)) {
                    results[last as usize].after[letter_index as usize] += 1;
                }
            }

            last = letter_index;
        }
    }

    // Sort by letter frequency in tracked positions
    results.sort_by(|l, r| r.count.cmp(&l.count));

    results
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum NeighborSide {
    Before,
    After
}

pub fn print_letter_neighbors(neighbors: &[LetterNeighbors; 26], side: NeighborSide) -> String {
    let mut result = String::new();

    for record in neighbors {
        let set_array = if side == NeighborSide::Before { &record.before } else { &record.after };

        // Sort neighbors by frequency descending
        let mut set = Vec::new();
        for (other_letter, count) in set_array.iter().enumerate() {
            set.push((other_letter as u8, *count));
        }
        set.sort_by(|l, r| r.1.cmp(&l.1));

        result += &format!("{} ", i2c(record.letter));
        result += &format!("{:4}", record.count);

        // Write each >1% found neighbor around this letter, with the percentage frequency
        for (other_letter, count) in set {
            let first_letter = if side == NeighborSide::Before { other_letter } else { record.letter };
            let last_letter = if side == NeighborSide::Before { record.letter } else { other_letter };
            let percentage = 100.0 * count as f64 / record.count as f64;

            if percentage > 1.0 {
                result += &format!(" | {}{} {:2.0}", i2c(first_letter), i2c(last_letter), percentage);
            }
        }

        result += "\n";
    }

    result
}

pub fn consonant_pairs(answers: &Vec<Word>) -> HashMap<(u8, u8), u16> {
    let mut result = HashMap::new();

    for answer in answers.iter() {
        let mut last = None;

        for letter in answer.iter_index() {
            if let Some(l) = last {
                if is_consonant(l) && is_consonant(letter) {
                    *result.entry((l, letter)).or_insert(0) += 1;
                }
            }

            last = Some(letter);
        }
    }

    result
}

pub fn print_consonant_pairs(pairs: &HashMap<(u8, u8), u16>) -> String {
    let mut pair_vec = Vec::new();

    for pair in pairs.iter() {
        pair_vec.push((*pair.1, i2c(pair.0.0), i2c(pair.0.1)));
    }

    // Sort by frequency descending
    pair_vec.sort_by(|l, r| r.0.cmp(&l.0));

    let mut result = String::new();
    for pair in pair_vec.iter() {
        result += &format!("{} | {}{}\n", pair.0, pair.1, pair.2); 
    }

    result
}

fn is_consonant(index: u8) -> bool {
    // Not 'A', 'E', 'I', 'O', 'U'
    index != 0 && index != 4 && index != 8 && index != 14 && index != 20
}

fn i2c(index: u8) -> char {
    (b'A' + index) as char
}

pub struct LetterCounts {
    letter: char,
    total: u16,
    per_position: [u16; 5],
}

/// Show how many times each letter appears across answers, and how often per position
pub fn letter_frequency(answers: &Vec<Word>) -> Vec<LetterCounts> {
    let mut counts = Vec::new();

    for i in 0..26 {
        let letter = (b'a' + i as u8) as char;
        counts.push(LetterCounts { letter: letter, total: 0u16, per_position: [0u16; 5] });
    }

    // Count occurrences of each letter (total and per position)
    for answer in answers.iter() {
        for (i, letter_index) in answer.iter_index().enumerate() {
            counts[letter_index as usize].total += 1;
            counts[letter_index as usize].per_position[i] += 1;
        }
    }

    // Sort by total per letter descending
    counts.sort_by(|l, r| r.total.cmp(&l.total));

    // Show the counts
    println!();
    println!("Frequency of Letters in Answers:");
    for count in counts.iter() {
        println!("{}: {} {:?}", count.letter, count.total, count.per_position);
    }

    counts
}

/// Compute the odds each letter is first
pub fn letter_first_odds(counts: &Vec<LetterCounts>) -> Vec<(char, f32)> {
    let mut first_odds = Vec::new();

    for letter in counts {
        let odds = if letter.total > 0 { letter.per_position[0] as f32 / letter.total as f32 } else { 0.0 };
        first_odds.push((letter.letter, odds));
    }

    first_odds.sort_by(|l, r| r.1.total_cmp(&l.1).then_with(|| l.0.cmp(&r.0)));

    println!();
    println!("Odds Letter is First if Present:");
    for (letter, odds) in first_odds.iter() {
        println!("{}: {:.1}%", letter, 100.0 * odds);
    }

    first_odds
}

// Compute how often answers have a repeated letter
pub fn repeat_letter_odds(answers: &Vec<Word>) -> f64 {
    let mut total = 0;
    let mut dupes = 0;

    for answer in answers.iter() {
        total += 1;
        if answer.has_repeat_letters() {
            dupes += 1;
        }
    }

    let odds = dupes as f64 / total as f64;
    
    println!();
    println!("Odds of Repeat Letter: {:.2}%", 100.0 * odds);
    
    odds
}

pub fn score_answers_by_turns(answers: &Vec<Word>, guesses: &Vec<Word>) -> Vec<(usize, Word, ClusterVector)> {
    let mut answer_cluster_sizes: Vec<Vec<usize>> = Vec::new();
    for _ in answers.iter() {
        answer_cluster_sizes.push(Vec::new());
    }

    let mut map = HashMap::new();
    for guess in guesses.iter() {
        // Find count per cluster for this guess
        rank::counts(&answers, *guess, &mut map);

        // Add the size of cluster each answer ended up in for this guess
        for (i, answer) in answers.iter().enumerate() {
            let resp = Response::score(*guess, *answer);
            let size_for_guess = *map.get(&resp).unwrap_or(&1);

            let answer_clusters = &mut answer_cluster_sizes[i];
            while answer_clusters.len() < size_for_guess {
                answer_clusters.push(0);
            }
            answer_clusters[size_for_guess - 1] += 1;
        }
    }

    let mut results = Vec::new();
    for (i, answer) in answers.iter().enumerate() {
        let cv = ClusterVector::new(answer_cluster_sizes[i].clone());
        let score = cv.total_turns_pessimistic();
        let score = score / guesses.len();
        results.push((score, *answer, cv));
    }

    results.sort_by(|l, r| r.0.cmp(&l.0));
    results
}

pub fn score_guesses_by_responses(answers: &Vec<Word>, guesses: &Vec<Word>) -> Vec<(usize, Word)> {
    let mut results = Vec::new();

    let mut map = HashMap::new();
    for guess in guesses.iter() {
        // Find count per cluster for this guess
        rank::counts(answers, *guess, &mut map);
        results.push((map.len(), *guess));
    }

    results.sort_by(|l, r| r.0.cmp(&l.0));
    results
}

// Look for bad guesses.
// This simply scores guess options by which reduce the answer count the least when no letters are found.
pub fn worst_guesses(answers: &Vec<Word>, guesses: &Vec<Word>) -> Vec<(usize, Word)> {
    let mut results = Vec::new();

    let mut map = HashMap::new();
    for guess in guesses.iter() {
        // Find count per cluster for this guess
        rank::counts(answers, *guess, &mut map);
        results.push((*map.get(&response::NONE).unwrap_or(&0), *guess));
    }

    results.sort_by(|l, r| r.0.cmp(&l.0));
    results
}


const LOSS_TURNS: usize = 7;

// Compute the expected chart (number of games for each number of turns) for a given strategy across all answers
/// Find how many games to expect with each turn count.
///  The strategy only depends on which 'answers' are left. Random guesses can be any of 'words', which must include them.
pub fn expected(player: &mut TreePlayer, to_try: &Vec<Word>, answers: &Vec<Word>, words: &Vec<Word>) -> [f64; 8] {
    let mut game_count_by_turn_count: [f64; 8] = [0f64; 8];

    let mut turn;
    let mut guesses = Vec::new();
    let mut answers_left = Vec::with_capacity(answers.len());
    let mut words_left = Vec::with_capacity(words.len());
    let mut constraint;

    for answer in to_try.iter() {
        //let _answer_string = answer.to_string();

        // Reset game state for this answer
        turn = 1;
        guesses.clear();
        answers_left.clear();
        answers_left.extend(answers);
        words_left.clear();
        words_left.extend(words);
        constraint = Constraint::new();

        // Follow the strategy until random guessing is specified
        while let Some(guess) = player.choose(&guesses, turn, &answers_left) {
            //let _guess_string = guess.to_string();

            // If we guess the answer, the game will always take exactly this many turns
            if guess == *answer {
                game_count_by_turn_count[turn] += 1f64;

                // Clear all answers to indicate the game is done 
                //  (distinct from the answer is the only remaining possible answer, where we'll use one more turn)
                words_left.clear();
                break;
            }

            turn += 1;
            guesses.push(guess);

            // Filter remaining answers to those with the same response as the guess
            let response = Response::score(guess, *answer);
            constraint.add(guess, response);
            answers_left.retain(|a| constraint.matches(*a) && Response::score(guess, *a) == response);
            words_left.retain(|a| constraint.matches(*a) && Response::score(guess, *a) == response);

            if words_left.len() == 1 { break; }
        }

        expected_random_recurse(turn, *answer, &words_left, 1f64, &mut game_count_by_turn_count);
    }

    game_count_by_turn_count
}

// Recurse to determine expected turns for the random end of a given game
fn expected_random_recurse(turn: usize, answer: Word, answers_left: &Vec<Word>, mut path_probability: f64, game_count_by_turn_count: &mut [f64; 8]) {
    if turn >= LOSS_TURNS {
        game_count_by_turn_count[LOSS_TURNS] += path_probability;
    } else {
        // The probability of each path is equal for each remaining answer
        path_probability /= answers_left.len() as f64;
        let mut inner_answers_left = Vec::with_capacity(answers_left.len());        

        for guess in answers_left.iter() {
            if *guess == answer {
                // If we guessed the answer, this is the remaining turn count
                game_count_by_turn_count[turn] += path_probability;
            } else {
                // Otherwise, find remaining possible answers and recurse with random guessing
                inner_answers_left.clear();
                let response = Response::score(*guess, answer);
                for other_answer in answers_left.iter() {
                    if other_answer != guess && Response::score(*guess, *other_answer) == response {
                        inner_answers_left.push(*other_answer);
                    }
                }

                expected_random_recurse(turn + 1, answer, &inner_answers_left, path_probability, game_count_by_turn_count);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use assert_float_eq::*;
    use crate::w;
    use super::*;

    //use std::{fs, path::Path};

    // Useful Test, but unreliable.
    //  Need to refactor method to return new file contents instead to avoid inconsistency depending on deletion vs. creation time.
    // #[test]
    // fn merge_answers_into_guesses() {
    //     // Delete valid.txt
    //     let base_path = "./tst/_o_er";
    //     let merged_path = format!("{}/{}", &base_path, "valid.txt");
    //     fs::remove_file(&merged_path).ok();

    //     // Request merge.
    //     super::merge_answers_into_guesses(&base_path);

    //     // Verify valid.txt exists, has correct word count, and has merged words in sorted order
    //     assert!(Path::new(&merged_path).exists());
    //     let valid = Word::parse_file(Path::new(&merged_path));
    //     assert_eq!(valid.len(), 76);
    //     assert_eq!(
    //         valid[0..5]
    //             .iter()
    //             .map(|w| w.to_string())
    //             .collect::<Vec<String>>(),
    //         ["boner", "borer", "bower", "boxer", "coder"]
    //     );

    //     fs::remove_file(&merged_path).ok();
    // }

    #[test]
    fn letter_stats() {
        let words = vec![w("every"), w("words"), w("there")];

        // Test counting letter position
        let counts = super::letter_frequency(&words);

        // Verify highest totals first (e = 4, r = 3), count per position correct
        assert_eq!(counts[0].letter, 'e');
        assert_eq!(counts[0].total, 4);
        assert_eq!(counts[0].per_position, [1, 0, 2, 0, 1]);

        assert_eq!(counts[1].letter, 'r');
        assert_eq!(counts[1].total, 3);
        assert_eq!(counts[1].per_position, [0, 0, 1, 2, 0]);

        // Test finding letter by position odds
        let odds = super::letter_first_odds(&counts);

        // 't' and 'w' were only first; sort is by odds and then letter, so 't' should sort first.
        assert_eq!(odds[0], ('t', 1.0));
        assert_eq!(odds[1], ('w', 1.0));

        // 'e' was first once out of 4 appearances.
        assert_eq!(odds[2], ('e', 1.0 / 4.0));

        // No other letters appeared first
        assert_eq!(odds[3].1, 0.0);

        // Test repeat letter odds; 2/3 have a repeat
        let repeat_odds = super::repeat_letter_odds(&words);
        assert_eq!(repeat_odds, 2.0 / 3.0);
    }

    #[test]
    fn is_consonant() {
        assert_eq!(false, super::is_consonant(b'A' - b'A'));
        assert_eq!(false, super::is_consonant(b'E' - b'A'));
        assert_eq!(false, super::is_consonant(b'I' - b'A'));
        assert_eq!(false, super::is_consonant(b'O' - b'A'));
        assert_eq!(false, super::is_consonant(b'U' - b'A'));

        assert_eq!(true, super::is_consonant(b'B' - b'A'));
        assert_eq!(true, super::is_consonant(b'F' - b'A'));
        assert_eq!(true, super::is_consonant(b'N' - b'A'));
        assert_eq!(true, super::is_consonant(b'V' - b'A'));
    }

    #[test]
    fn test_expected() {
        let strategy_text = std::fs::read_to_string(&"../data/v13.txt").unwrap();
        let tree = crate::wordle_tree::WordleTree::parse(strategy_text.lines()).unwrap();
        let mut player = crate::wordle_tree::tree_player::TreePlayer::new(&tree);
        
        // CLINT ..i.. SOARE ...re RIVED rI.E.
        let answer = w("fixer");
        let answers = vec![w("fiber"), w("fixer"), w("piper")];
        let mut result = [0f64; 8];
        
        expected_random_recurse(4, answer, &answers, 1f64, &mut result);
        assert_float_absolute_eq!(result[4], 2f64 / 6f64); // FIXER first
        assert_float_absolute_eq!(result[5], 3f64 / 6f64); // FIBER > FIXER (1/3 x 1) or PIPER > FIXER (1/3 x 1/2)
        assert_float_absolute_eq!(result[6], 1f64 / 6f64); // PIPER > FIBER > FIXER (1/3 x 1/2)

        let result = expected(&mut player, &vec![answer], &answers, &answers);
        assert_float_absolute_eq!(result[4], 2f64 / 6f64); // FIXER first
        assert_float_absolute_eq!(result[5], 3f64 / 6f64); // FIBER > FIXER (1/3 x 1) or PIPER > FIXER (1/3 x 1/2)
        assert_float_absolute_eq!(result[6], 1f64 / 6f64); // PIPER > FIBER > FIXER (1/3 x 1/2)

        // CLINT ..I.. SOARE ...re
        // FEVER first (1/4)
        // FEWER > FEVER (1/4)
        // FREER, REFER leave (FEWER, FEVER) (2/4 x 1/2)
        let answer = w("fever");
        let answers = vec![w("freer"), w("refer"), w("fewer"), w("fever")];
        let mut result = [0f64; 8];

        expected_random_recurse(4, answer, &answers, 1f64, &mut result);
        assert_float_absolute_eq!(result[4], 2f64 / 8f64); // FEVER first (1/4 x 1)
        assert_float_absolute_eq!(result[5], 4f64 / 8f64); // FEWER > FEVER (1/4 x 1), others > FEVER first (2/4 x 1/2)
        assert_float_absolute_eq!(result[6], 2f64 / 8f64); // others > FEWER > FEVER (2/4 x 1/2)

        let result = expected(&mut player, &vec![answer], &answers, &answers);
        assert_float_absolute_eq!(result[4], 2f64 / 8f64); // FEVER first (1/4 x 1)
        assert_float_absolute_eq!(result[5], 4f64 / 8f64); // FEWER > FEVER (1/4 x 1), others > FEVER first (2/4 x 1/2)
        assert_float_absolute_eq!(result[6], 2f64 / 8f64); // others > FEWER > FEVER (2/4 x 1/2)

        // CLINT ..i.. SOARE ...re RIVED, then either FIXER or a word which isn't an answer
        let answer = w("fixer");
        let result = expected(&mut player, &vec![answer], &vec![answer], &vec![w("fiber"), answer]);
        assert_float_absolute_eq!(result[4], 1f64 / 2f64);
        assert_float_absolute_eq!(result[5], 1f64 / 2f64);
    }
}
