use zentrale_engine::instructions::VISUAL;
use zentrale_transcript::markdown::{Drawing, accessible_answer, parse, parse_answer};

#[test]
fn the_diagrams_in_the_model_prompt_render_verbatim() {
    let blocks = parse_answer(VISUAL);
    assert!(!blocks.iter().any(|block| block.code.is_some()));
    let visuals: Vec<_> = blocks
        .iter()
        .filter_map(|block| block.visual.as_ref())
        .collect();
    assert_eq!(visuals.len(), 2);
    assert!(matches!(visuals[0].drawing, Drawing::Tikz(_)));
    assert!(matches!(visuals[1].drawing, Drawing::Svg(_)));
    let plain = accessible_answer(VISUAL);
    for visual in visuals {
        assert!(!visual.title.is_empty() && !visual.description.is_empty());
        assert!(plain.contains(&visual.label()));
    }
    assert!(!plain.contains("<svg"));
    assert!(!plain.contains(r"\draw"));
}

#[test]
fn diagrams_in_source_examples_stay_literal() {
    let examples: Vec<_> = VISUAL
        .split("\n\n")
        .filter(|part| part.starts_with("<!--"))
        .collect();
    assert_eq!(examples.len(), 2);
    for example in examples {
        assert!(parse(example).iter().all(|block| block.visual.is_none()));
        for language in ["markdown", "tikz", "svg", ""] {
            let code = format!("```{language}\n{example}\n```");
            let blocks = parse_answer(&code);
            assert_eq!(blocks.len(), 1);
            assert_eq!(blocks[0].code.as_deref(), Some(language));
            assert!(blocks[0].visual.is_none());
            assert!(blocks[0].text.contains(example));
            assert_eq!(accessible_answer(&code), code);
        }
    }
}

#[test]
fn incomplete_or_invalid_pictures_never_reach_the_worker() {
    let source = r"\begin{tikzpicture}\draw (0,0) -- (1,1);\end{tikzpicture}";
    let pending = format!("Before\n\n<!-- zentrale-visual v1\n{source}");
    assert_eq!(parse_answer(&pending).len(), 1);
    assert_eq!(accessible_answer(&pending).trim(), "Before");
    for invalid in [
        source.replace("end{tikzpicture}", "end{other}"),
        format!("{source}{source}"),
        format!("{source} extra"),
        format!("{}\n{source}", " ".repeat(32768)),
        r"\begin{tikzpicture}\end{tikzpicture}".into(),
        r"\input{other}".into(),
    ] {
        let answer = format!("Before\n\n<!-- zentrale-visual v1\n{invalid}\n-->\n\nAfter");
        let blocks = parse_answer(&answer);
        assert!(blocks.iter().all(|block| block.visual.is_none()));
        assert_eq!(blocks.last().unwrap().text, "After");
    }
}

#[test]
fn formulas_in_answers_preserve_adjacent_markdown() {
    let blocks = parse_answer(VISUAL);
    let formulas: Vec<_> = blocks
        .iter()
        .flat_map(|b| &b.spans)
        .filter_map(|(_, style)| style.math.as_ref())
        .collect();
    assert_eq!(formulas.len(), 2);
    assert!(!formulas[0].display);
    assert_eq!(&*formulas[0].tex, r"a \times b = c");
    assert!(formulas[1].display);
    assert!(formulas[1].tex.starts_with(r"\int_a^b"));

    let source = r"**Fläche** für $f(x) = x^2$ und $\Delta x$.
\[
\int_0^1 x^2\,dx = \frac{1}{3}
\]
[Weitere Beispiele](https://example.org)";
    let blocks = parse_answer(source);
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].text, r"Fläche für $f(x) = x^2$ und $\Delta x$.");
    assert!(blocks[0].spans[0].1.strong);
    assert_eq!(
        blocks[0]
            .spans
            .iter()
            .filter(|(_, s)| s.math.is_some())
            .count(),
        2
    );
    assert_eq!(
        &*blocks[1].spans[0].1.math.as_ref().unwrap().tex,
        r"\int_0^1 x^2\,dx = \frac{1}{3}"
    );
    assert_eq!(blocks[2].text, "Weitere Beispiele");
    assert_eq!(
        blocks[2].spans[0].1.link.as_deref(),
        Some("https://example.org")
    );
    assert_eq!(accessible_answer(source), source);
}

#[test]
fn code_prices_and_unfinished_formulas_remain_text() {
    let code = r"$x$ und \[x^2\]";
    let answer = format!("`{code}`\n\n```latex\n{code}\n```");
    let blocks = parse_answer(&answer);
    assert_eq!(blocks[0].text, code);
    assert!(blocks[0].spans[0].1.code);
    assert_eq!(blocks[1].text.trim(), code);
    assert_eq!(blocks[1].code.as_deref(), Some("latex"));
    for input in [
        &answer[..],
        r"Kostet $5 oder $10.",
        r"\$x\$",
        r"\\[x\\]",
        r"$x_1",
        r"\[\int_a^b",
    ] {
        assert!(
            parse_answer(input)
                .iter()
                .flat_map(|b| &b.spans)
                .all(|(_, s)| s.math.is_none()),
            "{input}"
        );
    }
}

#[test]
fn equations_work_in_lists_and_table_cells_and_respect_the_size_limit() {
    let source = r"- Zuerst $x_1$.
  \[ x_1 + x_2 = 3 \]
- Dann $$x_2 = 3 - x_1$$

| Term | Wert |
| --- | --- |
| $x_1$ | $1$ |";
    let blocks = parse_answer(source);
    assert_eq!(
        blocks
            .iter()
            .flat_map(|b| &b.spans)
            .filter(|(_, style)| style.math.as_ref().is_some_and(|formula| formula.display))
            .count(),
        2
    );
    let table = blocks.last().unwrap().table.as_ref().unwrap();
    assert!(
        table.rows[0]
            .iter()
            .all(|cell| cell.spans[0].1.math.is_some())
    );
    let over_limit = format!("${}$", "x".repeat(4097));
    let large = parse_answer(&over_limit);
    assert_eq!(large[0].text, over_limit);
    assert!(large[0].spans.is_empty());
}
