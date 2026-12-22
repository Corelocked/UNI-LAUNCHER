use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher};

/// Fuzzy-rank `(id, text)` pairs against `query`, best match first.
/// An empty query returns nothing; callers show the unfiltered list instead.
///
/// A few thousand titles rank in well under a millisecond, so this runs per
/// keystroke without a debounce on the Rust side.
pub fn rank<I>(query: &str, items: I) -> Vec<i64>
where
    I: IntoIterator<Item = (i64, String)>,
{
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
    let haystack: Vec<Candidate> = items.into_iter().map(|(id, text)| Candidate { id, text }).collect();
    pattern.match_list(haystack.iter(), &mut matcher).into_iter().map(|(c, _score)| c.id).collect()
}

struct Candidate {
    id: i64,
    text: String,
}

impl AsRef<str> for Candidate {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ranks_fuzzy_matches() {
        let items =
            vec![(1, "Counter-Strike 2".to_string()), (2, "Left 4 Dead 2".to_string()), (3, "VALORANT".to_string())];
        assert_eq!(super::rank("cs2", items.clone()), vec![1]);
        assert_eq!(super::rank("valo", items.clone()), vec![3]);
        assert!(super::rank("  ", items).is_empty());
    }
}
