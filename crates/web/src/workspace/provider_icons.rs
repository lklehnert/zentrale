//! Monochrome assets from @lobehub/icons-static-svg 1.107.0.
use super::*;
use gpui_kit::{Stateful, component::tooltip::Tooltip, svg};

pub(super) fn icon(brand: &str) -> Option<Stateful<gpui_kit::Div>> {
    let (name, image): (&str, &[u8]) = match brand {
        "anthropic" => (
            "Anthropic",
            include_bytes!("../../provider-icons/anthropic.svg"),
        ),
        "cerebras" => (
            "Cerebras",
            include_bytes!("../../provider-icons/cerebras.svg"),
        ),
        "chutes" => ("Chutes", include_bytes!("../../provider-icons/chutes.svg")),
        "commandcode" => (
            "Command Code",
            include_bytes!("../../provider-icons/commandcode.svg"),
        ),
        "deepseek" => (
            "DeepSeek",
            include_bytes!("../../provider-icons/deepseek.svg"),
        ),
        "fal" => ("fal.ai", include_bytes!("../../provider-icons/fal.svg")),
        "featherless" => (
            "Featherless",
            include_bytes!("../../provider-icons/featherless.svg"),
        ),
        "gemini" | "google" => (
            "Google Gemini",
            include_bytes!("../../provider-icons/gemini.svg"),
        ),
        "groq" => ("Groq", include_bytes!("../../provider-icons/groq.svg")),
        "mistral" => (
            "Mistral",
            include_bytes!("../../provider-icons/mistral.svg"),
        ),
        "ollama" => ("Ollama", include_bytes!("../../provider-icons/ollama.svg")),
        "openai" | "chatgpt" => ("OpenAI", include_bytes!("../../provider-icons/openai.svg")),
        "opencode" => (
            "OpenCode",
            include_bytes!("../../provider-icons/opencode.svg"),
        ),
        "openrouter" => (
            "OpenRouter",
            include_bytes!("../../provider-icons/openrouter.svg"),
        ),
        "replicate" => (
            "Replicate",
            include_bytes!("../../provider-icons/replicate.svg"),
        ),
        "together" => (
            "Together AI",
            include_bytes!("../../provider-icons/together.svg"),
        ),
        "venice" => ("Venice", include_bytes!("../../provider-icons/venice.svg")),
        _ => return None,
    };
    Some(
        div()
            .id("provider-icon")
            .flex_shrink_0()
            .child(svg().data(image).size_4().text_color(color(MUTED)))
            .tooltip(move |_, cx| cx.new(|_| Tooltip::new(name)).into()),
    )
}
