//! Small lexical highlighter for the selectable transcript. It never rewrites code.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Command,
    String,
    Number,
    Comment,
    Operator,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Shell,
    Python,
    Json,
    CLike,
    Literal,
}

pub fn spans(source: &str, language: &str) -> Vec<(Range<usize>, Token)> {
    use Language::*;
    let language = match language.split_whitespace().next().unwrap_or_default() {
        "sh" | "shell" | "bash" | "zsh" => Shell,
        "py" | "python" => Python,
        "json" | "jsonc" => Json,
        "rs" | "rust" | "js" | "javascript" | "ts" | "typescript" | "go" | "c" | "cpp" => CLike,
        _ => return Vec::new(),
    };
    let mut result = Vec::new();
    let mut offset = 0;
    let mut heredoc = None;
    for line in
        source[..source.floor_char_boundary(source.len().min(64 * 1024))].split_inclusive('\n')
    {
        if let Some((end, body)) = heredoc {
            if line.trim_matches(['\r', '\n']).trim_start_matches('\t') == end {
                let end = offset + line.trim_end_matches(['\r', '\n']).len();
                result.push((offset..end, Token::Operator));
                heredoc = None;
            } else if body == Literal {
                let end = offset + line.trim_end_matches(['\r', '\n']).len();
                if end > offset {
                    result.push((offset..end, Token::String));
                }
            } else {
                scan(line, offset, body, &mut result);
            }
        } else {
            heredoc = scan(line, offset, language, &mut result);
        }
        offset += line.len();
    }
    result
}

fn scan<'a>(
    line: &'a str,
    offset: usize,
    language: Language,
    spans: &mut Vec<(Range<usize>, Token)>,
) -> Option<(&'a str, Language)> {
    use Token::*;
    let mut rest = line;
    let mut command = language == Language::Shell;
    let mut heredoc = None;
    while let Some(c) = rest.chars().next() {
        let start = offset + line.len() - rest.len();
        let (len, token) = match c {
            '#' if matches!(language, Language::Shell | Language::Python) => {
                (rest.trim_end().len(), Some(Comment))
            }
            '/' if rest.starts_with("//")
                && matches!(language, Language::CLike | Language::Json) =>
            {
                (rest.trim_end().len(), Some(Comment))
            }
            '\'' | '"' | '`' => (quoted(rest, c), Some(String)),
            '<' if language == Language::Shell
                && rest.starts_with("<<")
                && !rest.starts_with("<<<") =>
            {
                let prefix = &line[..line.len() - rest.len()];
                heredoc = delimiter(&rest[2..]).map(|end| {
                    let python = prefix
                        .split(|c: char| c.is_whitespace() || "|&;>".contains(c))
                        .any(|word| {
                            matches!(word.rsplit('/').next(), Some("python" | "python3"))
                                || word.ends_with(".py")
                        });
                    (
                        end,
                        if python {
                            Language::Python
                        } else {
                            Language::Literal
                        },
                    )
                });
                (2, Some(Operator))
            }
            c if c.is_alphanumeric() || c == '_' => {
                let len = rest
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap_or(rest.len());
                let word = &rest[..len];
                let token = if c.is_ascii_digit() {
                    Some(Number)
                } else if keywords(language)
                    .split_ascii_whitespace()
                    .any(|key| key == word)
                {
                    Some(Keyword)
                } else if command || rest[len..].starts_with('(') {
                    Some(Command)
                } else {
                    None
                };
                command = false;
                (len, token)
            }
            c if "&|;<>=$".contains(c) => {
                command = language == Language::Shell && "&|;".contains(c);
                (c.len_utf8(), Some(Operator))
            }
            _ => (c.len_utf8(), None),
        };
        if let Some(token) = token {
            spans.push((start..start + len, token));
        }
        rest = &rest[len..];
    }
    heredoc
}

fn quoted(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (index, c) in text.char_indices().skip(1) {
        if c == quote && !escaped {
            return index + 1;
        }
        escaped = !escaped && c == '\\';
    }
    text.trim_end_matches(['\r', '\n']).len()
}

fn delimiter(text: &str) -> Option<&str> {
    let token = text
        .trim_start_matches('-')
        .split_ascii_whitespace()
        .next()?;
    let token = token.trim_matches(['\'', '"']);
    (!token.is_empty()
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    .then_some(token)
}

fn keywords(language: Language) -> &'static str {
    match language {
        Language::Shell => {
            "if then fi else elif for while until do done in case esac function return export local set"
        }
        Language::Python => {
            "async await try except finally raise import from as if elif else def class return for while in with and or not is pass break continue yield lambda True False None"
        }
        Language::Json => "true false null",
        Language::CLike => {
            "as async await break case catch class const continue default else enum export fn for function if impl import in let loop match mod mut new null pub ref return static struct switch throw trait true false type use var while"
        }
        Language::Literal => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_and_a_python_heredoc_keep_original_byte_boundaries() {
        let source =
            "pwd && python - <<'PY'\ntry:\n    print('Grüße')\nexcept ImportError:\n    pass\nPY\n";
        let styled: Vec<_> = spans(source, "sh")
            .into_iter()
            .map(|(range, token)| (&source[range], token))
            .collect();
        assert!(styled.contains(&("pwd", Token::Command)));
        assert!(styled.contains(&("try", Token::Keyword)));
        assert!(styled.contains(&("except", Token::Keyword)));
        assert!(styled.contains(&("'Grüße'", Token::String)));
        assert!(styled.contains(&("PY", Token::Operator)));
    }
}
