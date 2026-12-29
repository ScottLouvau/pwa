//! Write an Anki deck to memorize a strategy. Each card shows the guesses and responses so far,
//! and then the guess to make next and its characteristic word.

use std::{collections::HashSet, fs, io::Write, path::Path, time::{SystemTime, UNIX_EPOCH}};
use lib_wordle::{response::Response, scrappy::budget, word::Word, wordle_tree::{WordleGuess, WordleTree, WordleTreeIdentifier}};
use rusqlite::{params, Connection};
use serde_json::json;
use zip::{write::SimpleFileOptions, ZipWriter};

// The note type should stay the same for every deck, so Anki keeps only one copy.
const NOTE_TYPE: i64 = 1798500000001;
const TEMPLATE: &str = include_str!("../../other/wordle-svg/Template.svg");

// Each guess so far, with no response if the rule applies to any of them.
type Board = Vec<(Word, Option<Response>)>;

struct Card {
    board: Board,
    back: String,
}

/// Write a deck for the strategy file. Never replace an existing deck.
pub fn write(strategy: &str, output: &Path, name: Option<&str>) -> Result<(), String> {
    if output.exists() { return Err(format!("{} already exists. Choose a new output file.", output.display())); }

    let name = match name {
        Some(name) => name,
        None => output.file_stem().and_then(|s| s.to_str()).ok_or("Expected an output file name.")?,
    };

    let text = fs::read_to_string(strategy).map_err(|e| format!("{strategy}: {e}"))?;
    if text.trim().is_empty() { return Err(format!("{strategy} is empty.")); }

    let tree = WordleTree::parse(text.lines()).map_err(|e| format!("{strategy}: {e}"))?;
    let cards = cards(&tree);
    if cards.is_empty() { return Err("No rules to memorize.".into()); }

    let package = package(name, &cards)?;
    fs::File::create_new(output).and_then(|mut file| file.write_all(&package)).map_err(|e| format!("{}: {e}", output.display()))?;

    println!("Wrote {} cards to {} (deck '{name}')", cards.len(), output.display());
    Ok(())
}

// ---- Find the rules to memorize ----

fn cards(tree: &WordleTree) -> Vec<Card> {
    let mut cards = Vec::new();
    add_cards(tree, &budget::opening(tree), &mut Vec::new(), &mut cards);

    // Different ways to identify a situation can lead to the same board. The first one applies.
    let mut seen = HashSet::new();
    cards.retain(|card| seen.insert(image_name(&card.board)));
    cards
}

fn add_cards(tree: &WordleTree, opening: &[Word], board: &mut Board, cards: &mut Vec<Card>) {
    let WordleGuess::Specific(guess) = tree.next_guess else { return; };

    for child in tree.subtree.iter().flatten() {
        let response = match child.identifier {
            WordleTreeIdentifier::Any => None,
            WordleTreeIdentifier::Response(_, response) => Some(response),
            WordleTreeIdentifier::Cluster(word) => Some(Response::score(guess, word)),
            WordleTreeIdentifier::EqualsLength(length) => {
                eprintln!("Skipped the rule for {length} answers left, since there isn't a board to show for it.");
                continue;
            },
        };

        board.push((guess, response));

        // The standard guesses aren't exceptions to memorize, unless you chose a word to remember this one.
        let played = board.iter().map(|(word, _)| word);
        let standard = played.eq(opening.iter().take(board.len()));
        let expected = if standard { opening.get(board.len()) } else { None };

        let back = match (child.next_guess, child.characteristic) {
            (WordleGuess::Specific(next), Some(word)) => {
                if next == word || board.iter().any(|(g, r)| r.is_some_and(|r| Response::score(*g, word) != r)) {
                    eprintln!("Warning: {word} isn't a possible answer after {} {next}.", describe(board));
                }

                Some(format!("{} ({word})", next.to_string().to_ascii_uppercase()))
            },
            (WordleGuess::Specific(next), None) if expected != Some(&next) => Some(next.to_string().to_ascii_uppercase()),

            // Remember to skip a standard guess. Trees also list single answers this way, which aren't rules.
            (WordleGuess::Random, _) if expected.is_some() && matches!(child.identifier, WordleTreeIdentifier::Response(_, _)) => Some("* (guess)".into()),
            _ => None,
        };

        if let Some(back) = back { cards.push(Card { board: board.clone(), back }); }

        add_cards(child, opening, board, cards);
        board.pop();
    }
}

fn describe(board: &Board) -> String {
    board.iter().map(|(guess, response)| {
        format!("{} {}", guess.to_string().to_ascii_uppercase(), response.map_or("*".into(), |r| r.to_knowns_string(guess)))
    }).collect::<Vec<_>>().join(" ")
}

// ---- Draw the boards ----

// b = Black, y = Yellow, g = Green, e = Empty (any response)
fn tiles(response: Option<Response>) -> String {
    response.map_or("eeeee".into(), |r| r.iter().map(|tile| match tile {
        lib_wordle::response::Tile::Black => 'b',
        lib_wordle::response::Tile::Yellow => 'y',
        lib_wordle::response::Tile::Green => 'g',
    }).collect())
}

/// Name each image for its board. Don't depend on case, since macOS treats 'arE' and 'are' as the same file.
fn image_name(board: &Board) -> String {
    let rows: Vec<String> = board.iter().map(|(guess, response)| format!("{guess}-{}", tiles(*response))).collect();
    format!("wordle-{}.svg", rows.join("-"))
}

/// Draw a board like wordle-svg.
fn image(board: &Board) -> String {
    let mut output = TEMPLATE.replace("height=\"127\"", &format!("height=\"{}\"", 5 + board.len() * 61));

    for (row, (guess, response)) in board.iter().enumerate() {
        output += &format!("\n<g class=\"r{}\">", row + 1);

        for (col, (letter, tile)) in guess.to_string().to_ascii_uppercase().chars().zip(tiles(*response).chars()).enumerate() {
            output += &format!("\n<g class=\"c{}\">\n<rect class=\"t {tile}\" />\n<text>{letter}</text>\n</g>\n", col + 1);
        }

        output += "</g>\n";
    }

    output + "\n\n</svg>"
}

// ---- Write the Anki package ----

/// Build a zip with a SQLite collection, the images, and a list of image names.
fn package(name: &str, cards: &[Card]) -> Result<Vec<u8>, String> {
    let collection = collection(name, cards).map_err(|e| e.to_string())?;
    let mut media = serde_json::Map::new();
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));

    let mut add = |name: &str, contents: &[u8]| -> Result<(), String> {
        zip.start_file(name, SimpleFileOptions::default()).map_err(|e| e.to_string())?;
        zip.write_all(contents).map_err(|e| e.to_string())
    };

    add("collection.anki2", &collection)?;
    for (i, card) in cards.iter().enumerate() {
        add(&i.to_string(), image(&card.board).as_bytes())?;
        media.insert(i.to_string(), image_name(&card.board).into());
    }

    add("media", serde_json::Value::Object(media).to_string().as_bytes())?;
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// Identify a note by the deck and the situation, so importing a new version replaces the old answer
/// and keeps your progress. This is a FNV-1a hash, since the standard one can change between Rust versions.
fn note_id(deck: &str, board: &Board) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in deck.bytes().chain([0]).chain(image_name(board).bytes()) {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }

    format!("{hash:016x}")
}

fn collection(name: &str, cards: &[Card]) -> rusqlite::Result<Vec<u8>> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let (now, seconds) = (time.as_millis() as i64, time.as_secs() as i64);
    let deck = now;

    let field = |name: &str, ord: usize| json!({ "name": name, "ord": ord, "font": "Arial", "size": 20, "media": [], "rtl": false, "sticky": false });
    let models = json!({ NOTE_TYPE.to_string(): {
        "id": NOTE_TYPE, "name": "Wordle Strategy", "type": 0, "mod": 0, "usn": -1, "sortf": 0, "did": deck,
        "flds": [field("Front", 0), field("Back", 1)],
        "tmpls": [{ "name": "Card 1", "ord": 0, "qfmt": "{{Front}}", "afmt": "{{FrontSide}}\n\n<hr id=answer>\n\n{{Back}}", "bqfmt": "", "bafmt": "", "did": null }],
        "css": ".card {\n    font-family: arial;\n    font-size: 20px;\n    text-align: center;\n    color: black;\n    background-color: white;\n}\n",
        "latexPre": "", "latexPost": "", "req": [[0, "any", [0]]], "tags": [], "vers": [],
    }});

    let deck_json = |id: i64, name: &str| json!({
        "id": id, "name": name, "desc": "", "mod": seconds, "usn": -1, "conf": 1, "dyn": 0, "extendNew": 0, "extendRev": 0,
        "collapsed": false, "browserCollapsed": false, "newToday": [0, 0], "revToday": [0, 0], "lrnToday": [0, 0], "timeToday": [0, 0],
    });
    let decks = json!({ "1": deck_json(1, "Default"), deck.to_string(): deck_json(deck, name) });

    let settings = json!({
        "activeDecks": [1], "curDeck": 1, "curModel": NOTE_TYPE.to_string(), "nextPos": cards.len() + 1, "sortType": "noteFld", "sortBackwards": false,
        "addToCur": true, "collapseTime": 1200, "dueCounts": true, "estTimes": true, "newSpread": 0, "timeLim": 0,
    });
    let deck_settings = json!({ "1": {
        "id": 1, "name": "Default", "mod": 0, "usn": 0, "maxTaken": 60, "autoplay": true, "timer": 0, "replayq": true, "dyn": false,
        "new": { "bury": true, "delays": [1, 10], "initialFactor": 2500, "ints": [1, 4, 7], "order": 1, "perDay": 20, "separate": true },
        "rev": { "bury": true, "ease4": 1.3, "fuzz": 0.05, "ivlFct": 1, "maxIvl": 36500, "minSpace": 1, "perDay": 100 },
        "lapse": { "delays": [10], "leechAction": 0, "leechFails": 8, "minInt": 1, "mult": 0 },
    }});

    let mut db = Connection::open_in_memory()?;
    db.execute_batch(SCHEMA)?;

    let write = db.transaction()?;
    write.execute("INSERT INTO col VALUES (1, ?, ?, ?, 11, 0, 0, 0, ?, ?, ?, ?, '{}')",
        params![seconds, now, now, settings.to_string(), models.to_string(), decks.to_string(), deck_settings.to_string()])?;

    for (i, card) in cards.iter().enumerate() {
        let id = now + i as i64;
        let front = format!("<img src=\"{}\">", image_name(&card.board));
        let fields = format!("{front}\x1f{}", card.back);

        write.execute("INSERT INTO notes VALUES (?, ?, ?, ?, -1, '', ?, ?, 0, 0, '')",
            params![id, note_id(name, &card.board), NOTE_TYPE, seconds, fields, front])?;
        write.execute("INSERT INTO cards VALUES (?, ?, ?, 0, ?, -1, 0, 0, ?, 0, 0, 0, 0, 0, 0, 0, 0, '')",
            params![id, id, deck, seconds, i as i64 + 1])?;
    }

    write.commit()?;
    Ok(db.serialize(rusqlite::MAIN_DB)?.to_vec())
}

const SCHEMA: &str = "
CREATE TABLE col (id integer primary key, crt integer not null, mod integer not null, scm integer not null, ver integer not null,
    dty integer not null, usn integer not null, ls integer not null, conf text not null, models text not null, decks text not null,
    dconf text not null, tags text not null);
CREATE TABLE notes (id integer primary key, guid text not null, mid integer not null, mod integer not null, usn integer not null,
    tags text not null, flds text not null, sfld integer not null, csum integer not null, flags integer not null, data text not null);
CREATE TABLE cards (id integer primary key, nid integer not null, did integer not null, ord integer not null, mod integer not null,
    usn integer not null, type integer not null, queue integer not null, due integer not null, ivl integer not null, factor integer not null,
    reps integer not null, lapses integer not null, left integer not null, odue integer not null, odid integer not null, flags integer not null,
    data text not null);
CREATE TABLE revlog (id integer primary key, cid integer not null, usn integer not null, ease integer not null, ivl integer not null,
    lastIvl integer not null, factor integer not null, time integer not null, type integer not null);
CREATE TABLE graves (usn integer not null, oid integer not null, type integer not null);
CREATE INDEX ix_notes_usn ON notes (usn);
CREATE INDEX ix_notes_csum ON notes (csum);
CREATE INDEX ix_cards_usn ON cards (usn);
CREATE INDEX ix_cards_nid ON cards (nid);
CREATE INDEX ix_cards_sched ON cards (did, queue, due);
CREATE INDEX ix_revlog_usn ON revlog (usn);
CREATE INDEX ix_revlog_cid ON revlog (cid);
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_from_strategy() {
        let text = "(*, 0) -> clint
    (> ....., 435) -> soare
        (> S.A.E, 7) -> dumpy shave
            (> ..m.., 1) -> shame
    (> .l..., 189) -> salle
    (> C.I.., 8) -> soare cried
    (> ..IN., 32) -> *
    (cabin, 6) -> *
    (*, 0) -> soare
        (> ..are, 25) -> gybed";

        let cards = cards(&WordleTree::parse(text.lines()).unwrap());
        let found: Vec<(String, &str)> = cards.iter().map(|card| (describe(&card.board), card.back.as_str())).collect();
        let found: Vec<(&str, &str)> = found.iter().map(|(board, back)| (board.as_str(), *back)).collect();

        // Leave out the standard guesses, except for the one with a word to remember it by.
        assert_eq!(found, vec![
            ("CLINT ..... SOARE S.A.E", "DUMPY (shave)"),
            ("CLINT ..... SOARE S.A.E DUMPY ..m..", "SHAME"),
            ("CLINT .l...", "SALLE"),
            ("CLINT C.I..", "SOARE (cried)"),
            ("CLINT ..IN.", "* (guess)"),
            ("CLINT * SOARE ..are", "GYBED"),
        ]);

        assert_eq!(image_name(&cards[5].board), "wordle-clint-eeeee-soare-bbyyy.svg");
        assert_eq!(image(&cards[1].board).matches("<text>").count(), 15);
    }
}
