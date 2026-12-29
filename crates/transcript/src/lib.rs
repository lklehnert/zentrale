pub mod activity;
#[cfg(target_arch = "wasm32")]
pub mod dom;
pub mod markdown;
#[cfg(all(feature = "offline", target_arch = "wasm32"))]
mod offline;
pub mod patch;
pub mod syntax;
mod visual;

/// Catalogs can supply a vendor followed by the name of the model.
pub fn model_title(name: &str) -> &str {
    name.split_once(": ")
        .filter(|(vendor, model)| !vendor.trim().is_empty() && !model.trim().is_empty())
        .map_or(name, |(_, model)| model.trim())
}

#[cfg(test)]
mod tests {
    use super::model_title;

    #[test]
    fn response_labels_show_the_model() {
        assert_eq!(model_title("Mistral: Mistral 5 Flash"), "Mistral 5 Flash");
        assert_eq!(model_title("Anthropic: Claude: Custom"), "Claude: Custom");
        assert_eq!(model_title("gpt-5.4"), "gpt-5.4");
        assert_eq!(model_title("Fixture: "), "Fixture: ");
    }
}
