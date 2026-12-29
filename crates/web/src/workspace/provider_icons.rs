//! Local provider marks from @lobehub/icons-static-svg 1.107.0 and the providers.
use super::*;
use gpui_kit::{Image, ImageFormat, Stateful, component::tooltip::Tooltip, img, svg};
use std::sync::{Arc, OnceLock};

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
        // The provider publishes its disc mark at https://compute.cheap/favicon.png.
        "computecheap" => (
            "Compute Cheap",
            include_bytes!("../../provider-icons/computecheap.png"),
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
        "lebrel" => ("Lebrel", include_bytes!("../../provider-icons/lebrel.svg")),
        "mistral" => (
            "Mistral",
            include_bytes!("../../provider-icons/mistral.svg"),
        ),
        "nearai" => ("NEAR AI", include_bytes!("../../provider-icons/nearai.svg")),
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
        "privatemode" => (
            "Privatemode",
            include_bytes!("../../provider-icons/privatemode.svg"),
        ),
        "redpill" => (
            "RedPill",
            include_bytes!("../../provider-icons/redpill.svg"),
        ),
        "replicate" => (
            "Replicate",
            include_bytes!("../../provider-icons/replicate.svg"),
        ),
        "tinfoil" => (
            "Tinfoil",
            include_bytes!("../../provider-icons/tinfoil.svg"),
        ),
        "together" => (
            "Together AI",
            include_bytes!("../../provider-icons/together.svg"),
        ),
        "venice" => ("Venice", include_bytes!("../../provider-icons/venice.svg")),
        _ => return None,
    };
    let mark = if brand == "computecheap" {
        static DISC: OnceLock<Arc<Image>> = OnceLock::new();
        let disc =
            DISC.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, image.to_vec())));
        img(disc.clone()).size_4().into_any_element()
    } else {
        svg()
            .data(image)
            .size_4()
            .text_color(color(MUTED))
            .into_any_element()
    };
    Some(
        div()
            .id("provider-icon")
            .flex_shrink_0()
            .child(mark)
            .tooltip(move |_, cx| cx.new(|_| Tooltip::new(name)).into()),
    )
}
