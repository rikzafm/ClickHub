//! Forgiving text search: words in any order, skipped letters, and one typo in longer words.

/// How well `text` matches `query`; higher is better. `None` if it does not match.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let text = text.to_lowercase();
    let query = query.to_lowercase();
    // "ctrl+t" means the words "ctrl" and "t", but a lone "+" or "-" is a key to look for.
    let mut words: Vec<&str> =
        query.split(|c: char| c.is_whitespace() || c == '+').filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        words = query.split_whitespace().collect();
    }
    let mut total = 0;
    for word in words {
        total += word_score(word, &text)?;
    }
    // Prefer short names when the match is otherwise equal.
    Some(total * 10 - text.chars().count() as i32)
}

/// Indices of matching items, best first. An empty query keeps everything in order.
pub fn search<'a>(query: &str, items: impl Iterator<Item = &'a str>) -> Vec<usize> {
    if query.trim().is_empty() {
        return (0..items.count()).collect();
    }
    let mut hits: Vec<(i32, usize)> =
        items.enumerate().filter_map(|(i, t)| Some((score(query, t)?, i))).collect();
    hits.sort_by_key(|(score, i)| (-score, *i));
    hits.into_iter().map(|h| h.1).collect()
}

fn word_score(word: &str, text: &str) -> Option<i32> {
    let mut parts = text.split_whitespace();
    if parts.clone().any(|p| p == word) {
        return Some(100);
    }
    if parts.clone().any(|p| p.starts_with(word)) {
        return Some(80);
    }
    if text.contains(word) {
        return Some(60);
    }
    let letters: Vec<char> = word.chars().collect();
    if letters.len() >= 4 && parts.any(|p| one_typo(&letters, p)) {
        return Some(45);
    }
    scattered(&letters, text).map(|gaps| 40 - gaps)
}

/// The word's letters in order with others in between, each run starting a word or continuing.
/// Returns the number of skipped letters, or `None` if there are too many to be meaningful.
fn scattered(letters: &[char], text: &str) -> Option<i32> {
    let text: Vec<char> = text.chars().collect();
    let limit = 2 * letters.len() as i32;
    let starts_word = |i: usize| i == 0 || !text[i - 1].is_alphanumeric();
    (0..text.len())
        .filter(|&i| starts_word(i) && letters.len() > 1)
        .filter_map(|start| {
            let mut wanted = letters.iter().peekable();
            let mut gaps = 0;
            for c in &text[start..] {
                match wanted.peek() {
                    None => break,
                    Some(w) if *w == c => drop(wanted.next()),
                    Some(_) if *c != ' ' => gaps += 1,
                    Some(_) => {}
                }
            }
            (wanted.peek().is_none() && gaps <= limit).then_some(gaps)
        })
        .min()
}

/// Whether `word` is one wrong, missing, extra or swapped letter away from the start of `target`.
fn one_typo(word: &[char], target: &str) -> bool {
    let target: Vec<char> = target.chars().collect();
    let same = word.iter().zip(&target).take_while(|(a, b)| a == b).count();
    let rest = |skip_word: usize, skip_target: usize| {
        match (word.get(same + skip_word..), target.get(same + skip_target..)) {
            (Some(w), Some(t)) => t.starts_with(w),
            _ => false,
        }
    };
    let swapped = same + 1 < word.len()
        && same + 1 < target.len()
        && word[same] == target[same + 1]
        && word[same + 1] == target[same]
        && rest(2, 2);
    same > 0 && (swapped || rest(1, 1) || rest(0, 1) || rest(1, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: [&str; 8] = [
        "Close tab Ctrl + W", "Close window Alt + F4", "New tab Ctrl + T", "Volume up",
        "Screenshot Win + Shift + S", "Previous desktop Ctrl + Win + Left", "Next track", "T",
    ];

    fn find(query: &str) -> Vec<&'static str> {
        search(query, ITEMS.into_iter()).into_iter().map(|i| ITEMS[i]).collect()
    }

    #[test]
    fn finds_what_people_type() {
        assert_eq!(find("close tab")[0], ITEMS[0]);
        assert_eq!(find("tab close")[0], ITEMS[0]);
        assert_eq!(find("clsoe tab")[0], ITEMS[0]); // swapped letters
        assert_eq!(find("volme"), [ITEMS[3]]); // missing letter
        assert_eq!(find("volumme"), [ITEMS[3]]); // extra letter
        assert_eq!(find("scrsht"), [ITEMS[4]]); // skipped letters
        assert_eq!(find("prvdsk"), [ITEMS[5]]);
        assert_eq!(find("CTRL+T")[0], ITEMS[2]);
        assert_eq!(find("t")[0], "T");
    }

    #[test]
    fn rejects_noise_and_keeps_order_when_empty() {
        assert!(find("xyzzy").is_empty());
        assert!(find("close banana").is_empty());
        assert_eq!(find("  "), ITEMS);
        assert_eq!(score("+", "Num +").map(|_| ()), Some(()));
    }
}
