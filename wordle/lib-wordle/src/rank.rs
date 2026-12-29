use std::{collections::{HashMap, HashSet}, mem};
use crate::{bit_vector_slice::BitVectorSlice, clubs::Clubs};
use crate::{word::{Word, self}, response::{Response, ResponseSet}, cluster_vector::ClusterVector};

/// Split a cluster given a next guess - return a map of each distinct response and the answers which get that response.
pub fn split(cluster: &Vec<Word>, guess: Word, map: &mut HashMap<Response, Vec<Word>>) {
    map.clear();

    for answer in cluster.iter() {
        if guess == *answer { continue; }
        let response = Response::score(guess, *answer);
        let entry = map.entry(response);
        entry.or_insert(Vec::new()).push(*answer);
    }
}

/// Split a cluster given a next guess - return a map of each distinct response and the answers which get that response.
pub fn split_as_set(cluster: &Vec<Word>, guess: Word, map: &mut HashMap<ResponseSet, Vec<Word>>) -> usize {
    let mut excluded_count = 0;
    map.clear();

    for answer in cluster.iter() {
        if guess == *answer { 
            excluded_count += 1;
            continue; 
        }

        let mut set = ResponseSet::new();
        set.push(Response::score(guess, *answer));
        
        let entry = map.entry(set);
        entry.or_insert(Vec::new()).push(*answer);
    }

    excluded_count
}

/// Split a cluster given multiple subsequent guesses
pub fn split_all(cluster: &Vec<Word>, guesses: &Vec<Word>, start: ResponseSet, map: &mut HashMap<ResponseSet, Vec<Word>>) {
    map.clear();

    for answer in cluster {
        let mut responses = start.clone();

        for guess in guesses {
            let response = Response::score(*guess, *answer);
            responses.push(response);
        }

        map.entry(responses).or_insert(Vec::new()).push(*answer);
    }
}

/// Split a cluster given a next guess - return a map of each distinct response and the answers which get that response.
pub fn split_map(map: &HashMap<ResponseSet, Vec<Word>>, guess: Word, over_count: usize, next_map: &mut HashMap<ResponseSet, Vec<Word>>) -> usize {
    let mut excluded_count = 0;

    next_map.clear();
    for (responses, answers) in map.iter() {
        if answers.len() <= over_count {
            excluded_count += answers.len();
            continue;
        }

        for answer in answers.iter() {
            if guess == *answer { 
                excluded_count += 1;
                continue; 
            
            }
            let mut inner_key = responses.clone();
            let response = Response::score(guess, *answer);
            inner_key.push(response);

            next_map.entry(inner_key).or_insert(Vec::new()).push(*answer);
        }
    }

    excluded_count
}

/// Find all responses for a given next guess and the number of answers in each
pub fn counts(cluster: &Vec<Word>, guess: Word, map: &mut HashMap<Response, usize>) {
    map.clear();

    for answer in cluster.iter() {
        if guess == *answer { continue; }
        let response = Response::score(guess, *answer);
        let entry = map.entry(response);
        *entry.or_insert(0) += 1;
    }
}

/// Identify whether a cluster is "safe"; every word in a safe cluster will fully distinguish every other word.
/// This means any random word in the cluster can be guessed next.
pub fn is_safe_cluster(cluster: &Vec<Word>) -> bool {
    if cluster.len() < 3 { return true; }

    let mut map: HashSet<Response> = HashSet::new();

    for guess in cluster.iter() {
        map.clear();
        for answer in cluster.iter() {
            if guess == answer { continue; }
            let response = Response::score(*guess, *answer);

            if map.insert(response) == false {
                return false;
            }
        }
    }

    true
}

/// Compute predicted total turns.
pub fn total_turns_predicted_map<T>(map: &HashMap<T, Vec<Word>>) -> usize {
    ClusterVector::from_map(map).total_turns_predicted()
}

/// Compute pessimistic total turns. (Guess randomly and assume no information from responses)
pub fn total_turns_pessimistic_map<T>(map: &HashMap<T, Vec<Word>>) -> usize {
    ClusterVector::from_map(map).total_turns_pessimistic()
}

/// Compute ideal total turns. (Assume every cluster has one guess which will be correct or distinguish every other answer)
pub fn total_turns_ideal_map<T>(map: &HashMap<T, Vec<Word>>) -> usize {
    ClusterVector::from_map(map).total_turns_ideal()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scoring {
    Predicted,
    RandomAnswers,
    RandomNormal,           // Valid words the player might think are answers, including the answers.
    RandomValid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Score {
    pub turns: f64,
    pub letters_found: usize,
}

/// With only one or two matching words left, always guess one instead of following the strategy.
/// The words must include everything the player might guess, not only the answers.
pub fn guess_now(words: &Vec<Word>) -> bool {
    words.len() <= 2
}

/// Play the fixed guesses until solved or few enough words are left, then score the random continuation.
/// Count each distinct answer letter revealed during the opening once per game.
/// For RandomNormal and RandomValid, 'words' are the ones to guess randomly.
pub fn score_opening(answers: &Vec<Word>, words: &Vec<Word>, guesses: &Vec<Word>, scoring: Scoring) -> Score {
    let answer_set: HashSet<Word> = answers.iter().copied().collect();
    // split omits wins, including valid guesses that aren't answers.
    let words = if matches!(scoring, Scoring::RandomNormal | Scoring::RandomValid) { words } else { answers };
    let early = early_games(words, &answer_set, guesses);
    let mut score = score_fixed(answers, guesses, &early);

    let mut clusters = vec![words.iter().copied().filter(|w| !early.iter().any(|e| e.word == *w)).collect::<Vec<_>>()];
    let mut map = HashMap::new();
    for guess in guesses {
        let mut next = Vec::new();
        for cluster in clusters {
            split(&cluster, *guess, &mut map);
            next.extend(map.drain().map(|(_, words)| words));
        }
        clusters = next;
    }

    if scoring == Scoring::Predicted {
        let mut cv = ClusterVector::new(Vec::new());
        for cluster in clusters {
            cv.add(cluster.len());
        }
        score.turns += cv.total_turns_predicted() as f64;
    } else {
        let remaining = clusters.into_iter().map(|words| {
            let count = words.iter().filter(|w| answer_set.contains(*w)).count();
            (count, words)
        }).collect();
        score.turns += score_remaining(remaining, &answer_set, f64::INFINITY, &mut HashMap::new()).unwrap();
    }

    score
}

/// A word left when it was time to guess before all of the fixed guesses were played.
pub(crate) struct EarlyGame {
    pub word: Word,
    pub is_answer: bool,
    pub turns: f64,                // Total turns, including the fixed guesses played.
    letters_found: usize,
}

/// Find the games which stop following the fixed guesses early. Every matching word stops together.
pub(crate) fn early_games(words: &[Word], answers: &HashSet<Word>, guesses: &[Word]) -> Vec<EarlyGame> {
    let mut result = Vec::new();
    let mut clusters = vec![words.to_vec()];
    let mut map = HashMap::new();
    let mut letters = 0;

    for (i, guess) in guesses.iter().take(guesses.len().saturating_sub(1)).enumerate() {
        letters |= guess.letters_in_word();

        let mut next = Vec::new();
        for cluster in clusters {
            split(&cluster, *guess, &mut map);
            for (_, cluster) in map.drain() {
                if !guess_now(&cluster) { next.push(cluster); continue; }

                let turns = (i + 1) as f64 + (cluster.len() + 1) as f64 / 2.0;
                result.extend(cluster.iter().map(|w| EarlyGame {
                    word: *w,
                    is_answer: answers.contains(w),
                    turns,
                    letters_found: (letters & w.letters_in_word()).count_ones() as usize,
                }));
            }
        }

        clusters = next;
    }

    // Add up turns in the same order every time.
    result.sort_unstable_by_key(|e| e.word);
    result
}

pub(crate) fn score_fixed(answers: &[Word], guesses: &[Word], early: &[EarlyGame]) -> Score {
    let fixed_turns = |answer: &Word| guesses.iter().position(|g| g == answer).map_or(guesses.len(), |i| i + 1) as f64;
    let mut score = Score { turns: 0.0, letters_found: 0 };
    let mut letters = 0;
    for guess in guesses {
        letters |= guess.letters_in_word();
    }

    for answer in answers {
        score.turns += fixed_turns(answer);
        score.letters_found += (letters & answer.letters_in_word()).count_ones() as usize;
    }

    // Replace the totals for games which didn't play all of the fixed guesses.
    for game in early.iter().filter(|e| e.is_answer) {
        score.turns += game.turns - fixed_turns(&game.word);
        score.letters_found -= (letters & game.word.letters_in_word()).count_ones() as usize - game.letters_found;
    }

    score
}

/// Given (answer count, matching words) for each unsolved situation, stop as soon
/// as even the best possible continuation would miss the current top scores.
pub(crate) fn score_remaining(mut clusters: Vec<(usize, Vec<Word>)>, answers: &HashSet<Word>, limit: f64,
    cache: &mut HashMap<Vec<Word>, f64>) -> Option<f64> {
    clusters.retain(|(count, _)| *count > 0);
    // Finish cheap clusters first. A stable order also makes floating-point sums reproducible.
    clusters.sort_unstable_by_key(|(_, words)| (words.len(), words[0]));

    // Each answer takes one turn, plus at least one more unless guessed immediately.
    // This bound is exact for one or two matching words.
    let minimum = |count: usize, size: usize| count as f64 * (2.0 - 1.0 / size as f64);
    let mut turns = clusters.iter().map(|(count, words)| minimum(*count, words.len())).sum::<f64>();
    for (count, words) in clusters {
        if turns > limit + 1e-7 { return None; }
        if words.len() <= 2 { continue; }
        turns += random_turns_for(&words, answers, cache) - minimum(count, words.len());
        if cache.len() > 50000 { cache.clear(); }
    }
    Some(turns)
}

/// Only answers contribute turns, but every word in the cluster is equally likely to be guessed.
pub(crate) fn random_turns_for(words: &Vec<Word>, answers: &HashSet<Word>, cache: &mut HashMap<Vec<Word>, f64>) -> f64 {
    // Different guesses in a large cluster often lead to the same smaller cluster.
    if let Some(turns) = cache.get(words) { return *turns; }
    if words.len() <= BitVectorSlice::CAPACITY {
        let mut mask = BitVectorSlice::new();
        for (i, word) in words.iter().enumerate() {
            if answers.contains(word) { mask.add(i); }
        }

        if mask.count() == 0 { return 0.0; }
        let clubs = Clubs::new(words, words);
        let turns = clubs.count_random_turns_for(clubs.all_vector(), mask);
        if words.len() > 2 { cache.insert(words.clone(), turns); }
        return turns;
    }

    // Large clusters can occur after just one guess. Split normally until Clubs fits.
    let count = words.iter().filter(|word| answers.contains(*word)).count();
    if count == 0 { return 0.0; }

    let mut map = HashMap::new();
    let mut total = 0.0;
    for guess in words {
        split(words, *guess, &mut map);
        let mut children = map.values().collect::<Vec<_>>();
        children.sort_unstable_by_key(|words| words[0]);
        for cluster in children {
            total += random_turns_for(cluster, answers, cache);
        }
    }

    let turns = count as f64 + total / words.len() as f64;
    cache.insert(words.clone(), turns);
    turns
}

pub fn total_turns_random(cluster: &Vec<Word>) -> f64 {
    let answers = cluster.iter().copied().collect();
    random_turns_for(cluster, &answers, &mut HashMap::new())
}

pub fn total_turns_random_map<T>(clusters: &HashMap<T, Vec<Word>>) -> usize {
    total_turns_random_map_exact(clusters) as usize
}

pub fn total_turns_random_map_exact<T>(clusters: &HashMap<T, Vec<Word>>) -> f64 {
    let mut total = 0.0;

    for (_, cluster) in clusters.iter() {
        total += total_turns_random(cluster);
    }

    total
}

pub fn total_turns_perfect_map<T>(clusters: &HashMap<T, Vec<Word>>, valid: &Vec<Word>) -> usize {
    let mut strategy = Vec::new();
    total_turns_perfect_map_exact(clusters, valid, Some(&mut strategy)) as usize
}

pub fn total_turns_perfect_map_exact<T>(clusters: &HashMap<T, Vec<Word>>, valid: &Vec<Word>, strategy: Option<&mut Vec<(f64, usize, Word, Word)>>) -> f64 {
    let mut total = 0.0;

    if let Some(mut strat) = strategy {
        for (_, cluster) in clusters.iter() {
            total += total_turns_perfect(cluster, valid, Some(&mut strat));
        }
    } else {
        for (_, cluster) in clusters.iter() {
            total += total_turns_perfect(cluster, valid, None);
        }
    }

    total
}

pub fn total_turns_perfect(cluster: &Vec<Word>, valid: &Vec<Word>, strategy: Option<&mut Vec<(f64, usize, Word, Word)>>) -> f64 {
    let length = cluster.len();

    if length == 1 {
        // Singles will be guessed the next turn
        1.0
    } else if length == 2 {
        // A pair will take 1 + 2 = 3 total turns to guess.
        3.0
    } else {
        let mut options = Vec::new();

        let mut best_strategy: Vec<(f64, usize, Word, Word)> = Vec::new();

        let mut map: HashMap<Response, Vec<Word>> = HashMap::new();
        let mut count_map = HashMap::new();
        let mut current_strategy: Vec<(f64, usize, Word, Word)> = Vec::new();

        // Consider each in-cluster option
        let _in_cluster_ideal_turns = length - 1;
        let mut worst_in_cluster_ideal: Option<usize> = None;
        let mut best_in_cluster_ideal: Option<usize> = None;

        for guess in cluster.iter() {
            counts(cluster, *guess, &mut count_map);
            let score = ClusterVector::from_counts(&count_map).total_turns_ideal();

            if best_in_cluster_ideal == None || score < best_in_cluster_ideal.unwrap() {
                best_in_cluster_ideal = Some(score);
            }

            if worst_in_cluster_ideal == None || score > worst_in_cluster_ideal.unwrap() {
                worst_in_cluster_ideal = Some(score);
            }

            // ISSUE: We sometimes don't choose the alphabetically first best guess with this.
            // It seems like the order of words in the cluster isn't staying alphebetical?

            // if score == _in_cluster_ideal_turns && worst_in_cluster_ideal.unwrap() > best_in_cluster_ideal.unwrap() {
            //     options.clear();
            //     options.push((score, *guess, true));
            //     break;
            // }

            options.push((score, *guess, true));
        }

        // If the best in-cluster choice takes more than a perfect out-of-cluster choice, consider out-of-cluster options.
        //  Best case is the out-of-cluster guess and then the answer for each answer, so a total of 2 x cluster_size turns.
        let out_of_cluster_ideal = length;
        if length > 3 && best_in_cluster_ideal.unwrap() > out_of_cluster_ideal {
            let interesting_letters = word::interesting_letters(cluster);
            let terrible = 2 * length - 1;

            for guess in valid.iter() {
                if guess.letters_in_word() & interesting_letters == 0 { continue; }

                counts(cluster, *guess, &mut count_map);
                let score = ClusterVector::from_counts(&count_map).total_turns_ideal();

                // Terrible guesses leave every answer in the same cluster, and would cause infinite recursion
                if score == terrible { continue; }

                options.push((score, *guess, false));

                // Stop if an ideal split was found (everything to a single)
                if score <= out_of_cluster_ideal { 
                    break; 
                }
            }
        }

        // Sort by ideal turns ascending, in-cluster first, then alphabetical order
        // ISSUE: Not working right. 
        options.sort_by(|l, r| l.0.cmp(&r.0)
            .then_with(|| r.2.cmp(&l.2))
            .then_with(|| l.1.cmp(&r.1)));

        let mut best: Option<(f64, Word, bool)> = None;

        for (i, (score, guess, in_cluster)) in options.iter().enumerate() {
            // Stop when remaining option ideal turns are worse than actual turns found
            if let Some(best) = best {
                if i > 0 && *score as f64 >= best.0 { break; }
            }

            // Compute actual turns for this guess
            split(cluster, *guess, &mut map);
            current_strategy.clear();
            let turns = total_turns_perfect_map_exact(&map, &valid, Some(&mut current_strategy));

            // Keep the best guess found
            if best == None || turns < best.unwrap().0 {
                best = Some((turns, *guess, *in_cluster));
                mem::swap(&mut best_strategy, &mut current_strategy);
            }
        }

        // The total turns is one for the next turn (for every answer) plus turns after this guess
        let inner_total = (length as f64) + best.unwrap().0;

        // If any in-cluster option wasn't perfect, add a strategy for what we chose
        if best.unwrap().0 < worst_in_cluster_ideal.unwrap() as f64 || best.unwrap().2 == false {
            if let Some(strategy) = strategy {
                strategy.push((best.unwrap().0, length, cluster[0], best.unwrap().1));
                strategy.append(&mut best_strategy);
            }
        }
        
        inner_total
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;
    use super::{score_opening, Scoring};
    use crate::wv;
    use crate::{word::Word, response::{Response, ResponseSet}};

    #[test]
    fn score_fixed_guesses() {
        let answers = wv("civic, civil, vivid");
        let guesses = wv("civic, civil");
        for mode in [Scoring::Predicted, Scoring::RandomAnswers, Scoring::RandomValid] {
            let score = score_opening(&answers, &answers, &guesses, mode);

            // CIVIC leaves CIVIL and VIVID in different clusters, so guess each on turn two.
            assert_eq!(score.turns, 1.0 + 2.0 + 2.0);
            assert_eq!(score.letters_found, 3 + 3 + 2);
        }
    }

    #[test]
    fn one_answer_two_valid_words() {
        let answers = wv("crust");
        let valid = wv("clint, soare, crust, curst, lying");
        let guesses = wv("clint, soare");

        // CLINT leaves one or two words, so guess right away instead of playing SOARE.
        assert_eq!(score_opening(&answers, &valid, &guesses, Scoring::RandomAnswers).turns, 2.0);
        assert_eq!(score_opening(&answers, &valid, &guesses, Scoring::RandomValid).turns, 2.5);
    }

    #[test]
    fn random_valid_matches_random_answers() {
        let words = wv("belie, bible, bilge, liege");
        let score = score_opening(&words, &words, &Vec::new(), Scoring::RandomValid);
        assert_eq!(score.turns, super::total_turns_random(&words));
    }

    #[test]
    fn larger_than_clubs() {
        // Every wrong guess has a green B against every other wrong guess,
        // so an all-black response uniquely identifies AAAAA.
        let answers = wv("aaaaa");
        let mut valid = answers.clone();
        for first in 'b'..='q' {
            for second in 'b'..='q' {
                valid.push(w(&format!("bbb{first}{second}")));
            }
        }
        let score = score_opening(&answers, &valid, &Vec::new(), Scoring::RandomValid);
        assert_eq!(score.turns, 1.0 + 256.0 / 257.0);
    }

    #[test]
    fn score_clint_soare() {
        let answers = Word::parse_file(Path::new("../data/2315/answers.txt"));
        let valid = Word::parse_file(Path::new("../data/2315/valid.txt"));
        let guesses = wv("clint, soare");
        // Neither guess is an answer, but some games leave one or two words after CLINT.
        let score = score_opening(&answers, &valid, &guesses, Scoring::RandomValid);
        assert!((score.turns - 10144.770486786074).abs() < 0.000001);
        assert_eq!(score.letters_found, 7033);
        let score = score_opening(&answers, &valid, &guesses, Scoring::RandomAnswers);
        assert!((score.turns - 8557.510664905943).abs() < 0.000001);
    }

    // Add up the turns for every next guess without Clubs or a cache.
    fn slow_random_turns(cluster: &Vec<Word>) -> f64 {
        if cluster.len() <= 2 { return if cluster.len() == 1 { 1.0 } else { 3.0 }; }

        let mut total = 0.0;
        for guess in cluster {
            let mut map = HashMap::new();
            super::split(cluster, *guess, &mut map);
            total += map.values().map(slow_random_turns).sum::<f64>();
        }

        cluster.len() as f64 + total / cluster.len() as f64
    }

    #[test]
    fn random_turns_match_slow_version() {
        let answers = Word::parse_file(Path::new("../data/2315/answers.txt"));
        let mut map = HashMap::new();
        super::split(&answers, w("trace"), &mut map);

        for cluster in map.values().filter(|c| c.len() < 40) {
            assert!((super::total_turns_random(cluster) - slow_random_turns(cluster)).abs() < 1e-9);
        }
    }

    #[test]
    fn total_turns_random() {
        // Base cases: 1 for 1- cluster, 3 for 2-cluster
        assert_eq!(super::total_turns_random(&vec![w("aaaaa")]), 1.0);
        assert_eq!(super::total_turns_random(&vec![w("aaaaa"), w("bbbbb")]), 3.0);

        // Three cluster where no guess distinguishes the others
        //  Three next options. In each case, solving takes 1 + 2 + 3 turns across the three answers.
        //  So, 3 * (1 + 2 + 3) = 18 turns / 3 options = 6 total turns to solve on average.
        assert_eq!(super::total_turns_random(&vec![w("clash"), w("clasp"), w("class")]), 6.0);

        // Three cluster where every guess fully identifies the others
        //  Three next options. In each case, solving takes 1 + 2 + 2 turns across the three answers.
        //  So, 3 * (1 + 2 + 2) = 15 turns / 3 options = 5 total turns to solve on average.
        assert_eq!(super::total_turns_random(&vec![w("purse"), w("reuse"), w("verse")]), 5.0);

        // Four words that all distinguish each other alternative
        //  4 * (1 + 2 + 2 + 2) = 28 / 4 options = 7 total turns to solve on average.
        assert_eq!(super::total_turns_random(&vec![w("belie"), w("bible"), w("bilge"), w("liege")]), 7.0);

        // Four options.
        //   booze  6	[0, 0, 1]
        // * dodge  3	[3]
        // * gouge  3	[3]
        // * vogue  3	[3]
        //  Three of them distinguish the others and each take 7 turns. (1 + 2 + 2 + 2)
        //  Booze takes one turn when right, and one turn plus the "three fully identifies" otherwise
        //   (1 + (3 * (1 + 5) / 3) = 9 turns;
        //  So 3 * 7 + 1 * 9 = 30 / 4 options = 7.5 total on average.
        assert_eq!(super::total_turns_random(&vec![w("booze"), w("dodge"), w("gouge"), w("vogue")]), 7.5);
    }

    #[test]
    fn total_turns_perfect() {
        let valid = vec![w("crane"), w("spilt"), w("dumpy")];
        let mut strategy = Vec::new();

        // Base cases: 1 for 1- cluster, 3 for 2-cluster
        assert_eq!(super::total_turns_perfect(&vec![w("aaaaa")], &valid, Some(&mut strategy)), 1.0);
        assert_eq!(super::total_turns_perfect(&vec![w("aaaaa"), w("bbbbb")], &valid, Some(&mut strategy)), 3.0);

        // Three cluster where no guess distinguishes the others
        //  Three next options. In each case, solving takes 1 + 2 + 3 turns across the three answers.
        //  So, 3 * (1 + 2 + 3) = 18 turns / 3 options = 6 total turns to solve on average.
        assert_eq!(super::total_turns_perfect(&vec![w("clash"), w("clasp"), w("class")], &valid, Some(&mut strategy)), 6.0);

        // Three cluster where every guess fully identifies the others
        //  Three next options. In each case, solving takes 1 + 2 + 2 turns across the three answers.
        //  So, 3 * (1 + 2 + 2) = 15 turns / 3 options = 5 total turns to solve on average.
        assert_eq!(super::total_turns_perfect(&vec![w("purse"), w("reuse"), w("verse")], &valid, Some(&mut strategy)), 5.0);
        assert_eq!(strategy.len(), 0);

        // Three cluster where one fully identifies the others
        //  sissy or missy identify the other, but kiosk can't distinguish
        assert_eq!(super::total_turns_perfect(&vec![w("kiosk"), w("sissy"), w("missy")], &valid, Some(&mut strategy)), 5.0);

        // Verify "missy" recommended for "kiosk", costing two more turns after guess
        assert_eq!(strategy, vec![(2.0, 3, w("kiosk"), w("missy"))]);
        strategy.clear();

        // Four words that all distinguish each other alternative
        //  4 * (1 + 2 + 2 + 2) = 28 / 4 options = 7 total turns to solve on average.
        assert_eq!(super::total_turns_perfect(&vec![w("belie"), w("bible"), w("bilge"), w("liege")], &valid, Some(&mut strategy)), 7.0);
        assert_eq!(strategy.len(), 0);

        // Four options, at least one ideal
        //   booze  6	[0, 0, 1]
        // * dodge  3	[3]
        // * gouge  3	[3]
        // * vogue  3	[3]
        // (1 + 2 + 2 + 2) = 7.0 turns for best vs. (1 + (2 + 3 + 3)) = 9.0 turns worst
        assert_eq!(super::total_turns_perfect(&vec![w("booze"), w("dodge"), w("gouge"), w("vogue")], &valid, Some(&mut strategy)), 7.0);

        // Verify "dodge" recommended for "booze"
        assert_eq!(strategy, vec![(3.0, 4, w("booze"), w("dodge"))]);
        strategy.clear();

        // Four options where an out-of-cluster choice is best
        //  x dumpy -> 2 + 2 + 2 + 2 = 8.0 (vs 1 + 2 + 3 + 4 = 10.0)
        assert_eq!(super::total_turns_perfect(&vec![w("ddddd"), w("uuuuu"), w("mmmmm"), w("ppppp")], &valid, Some(&mut strategy)), 8.0);
        assert_eq!(strategy, vec![(4.0, 4, w("ddddd"), w("dumpy"))]);
        strategy.clear();

        // Four options with no ideal choices
        //  x dumpy -> 2 + 2 + 2 + 3 = 9.0
        assert_eq!(super::total_turns_perfect(&vec![w("ddddd"), w("uuuuu"), w("xxxxx"), w("zzzzz")], &valid, Some(&mut strategy)), 9.0);
        assert_eq!(strategy, vec![(5.0, 4, w("ddddd"), w("dumpy"))]);
        strategy.clear();

        // Four options with all awful choices
        //  1 + 2 + 3 + 4 = 10.0
        assert_eq!(super::total_turns_perfect(&vec![w("bbbbb"), w("ddddd"), w("fffff"), w("ggggg")], &valid, Some(&mut strategy)), 10.0);
        assert_eq!(strategy.len(), 0);

        assert_eq!(strategy.len(), 0);

    }

    #[test]
    fn split() {
        let cluster = vec![w("scamp"), w("shack"), w("smack")];
        let mut map = HashMap::new();
        super::split(&cluster, w("dumpy"), &mut map);
        assert_eq!(map.len(), 3);
        assert_eq!(map[&r("bbyyb")], vec![w("scamp")]);
        assert_eq!(map[&r("bbbbb")], vec![w("shack")]);
        assert_eq!(map[&r("bbybb")], vec![w("smack")]);

        let cluster = vec![w("syrup"), w("shrub"), w("shrug")];
        super::split(&cluster, w("dumpy"), &mut map);
        assert_eq!(map.len(), 2);
        assert_eq!(map[&r("bybyy")], vec![w("syrup")]);
        assert_eq!(map[&r("bybbb")], vec![w("shrub"), w("shrug")]);
    }

    #[test]
    fn split_all() {
        let cluster = vec![w("cable"), w("cause"), w("cache"), w("caste"), w("canoe")];
        let mut start = ResponseSet::new();
        start.push(Response::score(w("carve"), *cluster.first().unwrap()));

        let mut map = HashMap::new();
        super::split_all(&cluster, &vec![w("downy"), w("plumb")], start, &mut map);
        assert_eq!(map.len(), 4);
        assert_eq!(map[&rs(vec!["GGbbG", "bbbbb", "bbbbb"])], vec![w("cache"), w("caste")]);
        assert_eq!(map[&rs(vec!["GGbbG", "bbbbb", "bbGbb"])], vec![w("cause")]);
        assert_eq!(map[&rs(vec!["GGbbG", "bbbbb", "bYbbY"])], vec![w("cable")]);
        assert_eq!(map[&rs(vec!["GGbbG", "bYbYb", "bbbbb"])], vec![w("canoe")]);
    }

    #[test]
    fn cluster_safe() {
        // ..ack words can distinguish each other from scamp. Scamp has 'm' to distinguish sMack from shack
        let cluster = vec![w("scamp"), w("shack"), w("smack")];
        assert_eq!(super::is_safe_cluster(&cluster), true);

        // syrup does not have 'b' or 'g', so can't distinguish "shrub" from "shrug"
        let cluster = vec![w("syrup"), w("shrub"), w("shrug")];
        assert_eq!(super::is_safe_cluster(&cluster), false);

        // Base Case: All clusters under size three are safe (guess any one and one or fewer will be left)
        let cluster = vec![w("shrub"), w("shrug")];
        assert_eq!(super::is_safe_cluster(&cluster), true);
    }

    fn w(text: &str) -> Word {
        Word::new(text).unwrap()
    }

    fn r(text: &str) -> Response {
        Response::from_str(text).unwrap()
    }

    fn rs(parts: Vec<&str>) -> ResponseSet {
        let mut result = ResponseSet::new();

        for part in parts {
            result.push(r(part));
        }

        result
    }
}
