//! Finding texts by a few of their letters.

/// The least a matched character counts.
const MATCHED: i32 = 1;

/// What a character counts more at the start of a word.
const START: i32 = 10;

/// What a character counts more right behind the one matched before it.
const NEXT: i32 = 10;

/// How well a text matches and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// The higher, the better.
    pub score: i32,
    /// The matched characters, as indexes into the text's characters in rising order.
    pub places: Vec<usize>,
}

/// Matches `text` when it holds the letters of each word of `query` in their order, in any case and
/// with others between them. Letters next to each other and at the start of words score higher.
pub fn find(query: &str, text: &str) -> Option<Match> {
    let text: Vec<char> = text.chars().collect();
    let mut found = Match {
        score: 0,
        places: Vec::new(),
    };
    for word in query.split_whitespace() {
        let word = find_word(word, &text)?;
        found.score += word.score;
        found.places.extend(word.places);
    }
    found.places.sort_unstable();
    found.places.dedup();
    Some(found)
}

/// The best way to find the letters of `word` in `text`.
fn find_word(word: &str, text: &[char]) -> Option<Match> {
    // For each letter so far, how well the word matches up to it when it is found at each place, and
    // where the letter before it is then.
    let mut rows: Vec<Vec<Option<(i32, usize)>>> = Vec::new();
    for letter in word.chars().map(lowercase) {
        let before = rows.last();
        // The best place of the letter before that isn't right in front of the current one.
        let mut apart: Option<(i32, usize)> = None;
        let row = (0..text.len())
            .map(|place| {
                let previous = match before {
                    None => Some((0, place)),
                    Some(before) => {
                        let score = |place: usize| Some((before.get(place)?.as_ref()?.0, place));
                        if let Some(earlier) = place.checked_sub(2).and_then(score)
                            && apart.is_none_or(|apart| earlier.0 > apart.0)
                        {
                            apart = Some(earlier);
                        }
                        let next = place
                            .checked_sub(1)
                            .and_then(score)
                            .map(|(score, place)| (score + NEXT, place));
                        next.into_iter()
                            .chain(apart)
                            .max_by_key(|(score, _)| *score)
                    }
                };
                let (score, previous) = previous.filter(|_| lowercase(text[place]) == letter)?;
                let start = if starts_word(text, place) { START } else { 0 };
                Some((score + MATCHED + start, previous))
            })
            .collect();
        rows.push(row);
    }

    let last = rows.last()?;
    let (score, mut place) = last
        .iter()
        .enumerate()
        .filter_map(|(place, found)| Some((found.as_ref()?.0, place)))
        // The first of several equally good ones.
        .rev()
        .max_by_key(|(score, _)| *score)?;
    let mut places = Vec::new();
    for row in rows.iter().rev() {
        places.push(place);
        if let Some((_, previous)) = row[place] {
            place = previous;
        }
    }
    places.reverse();
    Some(Match { score, places })
}

fn lowercase(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Whether a word starts at `place`, which a capital letter after a small one does too.
fn starts_word(text: &[char], place: usize) -> bool {
    let Some(before) = place.checked_sub(1).map(|before| text[before]) else {
        return true;
    };
    !before.is_alphanumeric() || (before.is_lowercase() && text[place].is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(query: &str, text: &str) -> Option<Vec<usize>> {
        find(query, text).map(|found| found.places)
    }

    /// The texts that `query` finds, the best first.
    fn ranked<'a>(query: &str, texts: &[&'a str]) -> Vec<&'a str> {
        let mut found: Vec<_> = texts
            .iter()
            .filter_map(|text| Some((find(query, text)?.score, *text)))
            .collect();
        found.sort_by_key(|(score, _)| -score);
        found.into_iter().map(|(_, text)| text).collect()
    }

    #[test]
    fn letters_match_in_their_order_and_any_case() {
        assert_eq!(places("OPEN", "Open File"), Some(vec![0, 1, 2, 3]));
        assert_eq!(places("of", "Open File"), Some(vec![0, 5]));
        assert_eq!(places("fo", "Open File"), None);
        assert_eq!(places("", "Open File"), Some(vec![]));
        assert_eq!(places("a", ""), None);
    }

    #[test]
    fn words_match_in_any_order() {
        assert_eq!(
            places("file open", "Open File"),
            Some(vec![0, 1, 2, 3, 5, 6, 7, 8])
        );
        assert_eq!(places("file close", "Open File"), None);
    }

    #[test]
    fn it_matches_the_start_of_a_word_rather_than_its_middle() {
        assert_eq!(places("tab", "Settable Tab"), Some(vec![9, 10, 11]));
        assert_eq!(places("s", "aSs"), Some(vec![1]));
    }

    #[test]
    fn whole_words_and_initials_come_first() {
        assert_eq!(
            ranked("set", &["Select All Text", "Reset Time", "Open Settings"]),
            ["Select All Text", "Open Settings", "Reset Time"],
        );
        assert_eq!(
            ranked("nt", &["Go to Definition", "Next Tab"]),
            ["Next Tab", "Go to Definition"]
        );
    }

    #[test]
    fn letters_outside_ascii_match() {
        assert_eq!(places("übe", "Die Übersicht"), Some(vec![4, 5, 6]));
    }
}
