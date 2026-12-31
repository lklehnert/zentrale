use zentrale_engine::instructions::VISUAL;
use zentrale_transcript::markdown::{accessible_answer, parse_answer};

#[test]
fn the_diagram_in_the_model_prompt_renders_verbatim() {
    let blocks = parse_answer(VISUAL);
    assert!(!blocks.iter().any(|block| block.code.is_some()));
    let visuals: Vec<_> = blocks
        .iter()
        .filter_map(|block| block.visual.as_ref())
        .collect();
    assert_eq!(visuals.len(), 1);
    let visual = visuals[0];
    assert!(!visual.title.is_empty() && !visual.description.is_empty());
    let plain = accessible_answer(VISUAL);
    assert!(plain.contains(&visual.label()));
    assert!(!plain.contains("<svg"));
}
