use regex::{Regex, RegexBuilder};
use std::ops::Range;

// A search for a space can match millions of times. Store a byte range for each
// group of hits. Navigation rescans at most one group.
const STRIDE: usize = 128;

struct Group {
    first: usize,
    bytes: Range<usize>,
}

pub(super) struct Search {
    regex: Regex,
    groups: Vec<Group>,
    pub count: usize,
    pub current: usize,
    pub active: Range<usize>,
}

impl Search {
    pub fn new(text: &str, query: &str) -> Result<Self, regex::Error> {
        let regex = RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()?;
        let mut groups = Vec::<Group>::new();
        let mut count = 0usize;
        let mut active = 0..0;
        for hit in regex.find_iter(text) {
            if count == 0 {
                active = hit.range();
            }
            match groups.last_mut() {
                Some(group)
                    if count - group.first < STRIDE && hit.end() - group.bytes.start < 8192 =>
                {
                    group.bytes.end = hit.end()
                }
                _ => groups.push(Group {
                    first: count,
                    bytes: hit.range(),
                }),
            }
            count += 1;
        }
        Ok(Self {
            regex,
            groups,
            count,
            current: 0,
            active,
        })
    }

    pub fn advance(&mut self, text: &str, backwards: bool) {
        if self.count == 0 {
            return;
        }
        self.current = if backwards {
            (self.current + self.count - 1) % self.count
        } else {
            (self.current + 1) % self.count
        };
        let index = self.groups.partition_point(|g| g.first <= self.current) - 1;
        let group = &self.groups[index];
        let start = group.bytes.start;
        let hit = self
            .regex
            .find_iter(&text[group.bytes.clone()])
            .nth(self.current - group.first)
            .unwrap();
        self.active = start + hit.start()..start + hit.end();
    }

    pub fn matches<'a>(
        &'a self,
        text: &'a str,
        rows: Range<usize>,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        let first = self.groups.partition_point(|g| g.bytes.end <= rows.start);
        self.groups[first..]
            .iter()
            .take_while(move |g| g.bytes.start < rows.end)
            .flat_map(move |g| {
                self.regex
                    .find_iter(&text[g.bytes.clone()])
                    .map(move |hit| g.bytes.start + hit.start()..g.bytes.start + hit.end())
            })
            .filter(move |hit| hit.start < rows.end && hit.end > rows.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigating_frequent_matches_wraps_in_both_directions_and_finds_cross_row_hits() {
        let text = "xÉ[1]".repeat(10001);
        let mut search = Search::new(&text, "é[1]").unwrap();
        assert_eq!(search.count, 10001);
        search.advance(&text, true);
        assert_eq!(search.active, text.len() - 5..text.len());
        assert_eq!(
            search.matches(&text, text.len() - 1..text.len()).next(),
            Some(search.active.clone())
        );
        search.advance(&text, false);
        assert_eq!(search.active, 1..6);
    }
}
