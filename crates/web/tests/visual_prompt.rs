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
