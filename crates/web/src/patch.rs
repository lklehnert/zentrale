//! Track both line numbers in unified diffs, independently of display pages.
#[derive(Default)]
pub struct Coordinates(Option<(u64, u64)>);

fn range(value: &str, sign: char) -> Option<u64> {
    let offsets = value.strip_prefix(sign)?;
    let start = match offsets.split_once(',') {
        Some((start, count)) => {
            count.parse::<u64>().ok()?;
            start
        }
        None => offsets,
    };
    start.parse().ok()
}

fn hunk(line: &str) -> Option<(u64, u64)> {
    let (ranges, _) = line.strip_prefix("@@ ")?.split_once(" @@")?;
    let (left, right) = ranges.split_once(' ')?;
    Some((range(left, '-')?, range(right, '+')?))
}

impl Coordinates {
    pub fn line(&mut self, line: &str) -> (&'static str, String) {
        if line.starts_with("@@") || line.starts_with("diff ") {
            self.0 = hunk(line);
        }
        let Some((old, new)) = self.0 else {
            return ("metadata", String::new());
        };
        let (kind, number, advance) = match line.as_bytes().first() {
            Some(b'+') => ("added", format!("       {new:>6}"), (0, 1)),
            Some(b'-') => ("removed", format!("{old:>6}       "), (1, 0)),
            Some(b' ') => ("context", format!("{old:>6} {new:>6}"), (1, 1)),
            _ => return ("metadata", String::new()),
        };
        self.0 = old.checked_add(advance.0).zip(new.checked_add(advance.1));
        (kind, number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headers_and_code_have_distinct_coordinates() {
        let mut pos = Coordinates::default();
        for line in ["--- a", "+++ b", "@@ -8,2 +18,2 @@ fn"] {
            assert_eq!(pos.line(line).0, "metadata");
        }
        assert_eq!(pos.line("---").0, "removed");
        assert_eq!(pos.line("+++").0, "added");
        pos.line("\\ No newline at end of file");
        assert_eq!(
            pos.line(" shared").1.split_whitespace().collect::<Vec<_>>(),
            ["9", "19"]
        );
        pos.line("@@ -23 +42 @@");
        assert_eq!(pos.line("+ text").1.trim(), "42");
        pos.line("@@ -xyz +999 @@");
        assert_eq!(pos.line("+broken").0, "metadata");
    }
}
