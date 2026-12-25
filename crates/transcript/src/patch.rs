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

pub struct Line<'a> {
    pub kind: &'static str,
    pub text: &'a str,
    pub old: Option<u64>,
    pub new: Option<u64>,
}

impl Coordinates {
    pub fn parse<'a>(&mut self, line: &'a str) -> Line<'a> {
        let mut item = Line {
            kind: "metadata",
            text: line,
            old: None,
            new: None,
        };
        if line.starts_with("@@") || line.starts_with("diff ") {
            self.0 = hunk(line);
            if self.0.is_some() {
                item.kind = "hunk"
            }
            return item;
        }
        let Some((old, new)) = self.0 else {
            return item;
        };
        item.kind = match line.as_bytes().first() {
            Some(b'+') => "added",
            Some(b'-') => "removed",
            Some(b' ') => "context",
            _ => {
                item.kind = "note";
                return item;
            }
        };
        item.text = &line[1..];
        item.old = (item.kind != "added").then_some(old);
        item.new = (item.kind != "removed").then_some(new);
        self.0 = old
            .checked_add(item.old.is_some() as u64)
            .zip(new.checked_add(item.new.is_some() as u64));
        item
    }

    pub fn line(&mut self, line: &str) -> (&'static str, String) {
        let item = self.parse(line);
        match (item.old, item.new) {
            (Some(old), Some(new)) => (item.kind, format!("{old:>6} {new:>6}")),
            (Some(old), None) => (item.kind, format!("{old:>6}       ")),
            (None, Some(new)) => (item.kind, format!("       {new:>6}")),
            _ => ("metadata", String::new()),
        }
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
