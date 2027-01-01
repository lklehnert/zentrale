use super::*;
use attachments::{MAX_FILE, MAX_FILES, MAX_TOTAL};

#[derive(Clone)]
pub struct Input {
    name: String,
    bytes: Arc<Zeroizing<Vec<u8>>>,
}

impl Input {
    pub fn new(name: String, bytes: Vec<u8>) -> Self {
        Self {
            name,
            bytes: Arc::new(Zeroizing::new(bytes)),
        }
    }

    pub fn pdf_bytes(&self) -> usize {
        if mime(&self.name, &self.bytes) == "application/pdf" {
            self.bytes.len()
        } else {
            0
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

#[derive(serde::Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub size: usize,
}

impl Entry {
    pub fn valid(&self) -> bool {
        self.size <= MAX_FILE as usize
            && attachments::filename(&self.name).as_deref() == Some(&self.name)
    }
}

// Limit the whole turn before encoding any PDF. The provider receives
// the active messages again after every tool result.
const INLINE_PDFS: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Inputs {
    files: Vec<(Entry, Input)>,
    bytes: usize,
    reference_pdfs: bool,
}

impl Inputs {
    pub fn for_turn(pdf_bytes: usize, endpoint: &endpoint::Endpoint, has_vm: bool) -> Result<Self> {
        // Our Responses adapter only accepts text and images as native parts.
        let reference_pdfs = pdf_bytes > INLINE_PDFS || (pdf_bytes > 0 && endpoint.chatgpt());
        if reference_pdfs && !has_vm {
            return Err(Error::ActionRequired(if endpoint.chatgpt() {
                "Wähle für PDFs im ChatGPT-Plan eine Maschine oder einen Pool aus."
            } else {
                "Für PDFs über insgesamt 4 MiB wähle eine Maschine oder einen Pool aus oder sende kleinere Dateien."
            }));
        }
        Ok(Self {
            reference_pdfs,
            ..Self::default()
        })
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&Entry, &Input)> {
        self.files.iter().map(|(entry, file)| (entry, file))
    }

    pub fn append(&mut self, parts: &mut Vec<Value>, file: Input) {
        let size = file.bytes.len();
        let mut description = json!({"filename":file.name});
        let Some(mut name) = attachments::filename(&file.name).filter(|_| {
            self.files.len() < MAX_FILES
                && size <= MAX_FILE as usize
                && self.bytes + size <= MAX_TOTAL as usize
        }) else {
            description["error"] = "Attachment exceeds the input limits for this turn.".into();
            parts.push(json!({"type":"text","text":description.to_string()}));
            return;
        };
        name.truncate(200);
        description["vm_path"] = format!("$ZENTRALE_INPUTS/{}/{name}", self.files.len() + 1).into();
        let kind = mime(&file.name, &file.bytes);
        if kind == "application/pdf" && self.reference_pdfs {
            description["size"] = size.into();
            description["instructions"] = r#"Use run_shell and pdfinfo to inspect this PDF. Extract relevant pages with pdftotext -layout -f N -l M "<vm_path>" - using the path above. Use OCR for scans if needed. Avoid printing the entire document."#.into();
        }
        if kind == "text/plain" {
            description["content"] = std::str::from_utf8(&file.bytes).unwrap().into();
        }
        parts.push(json!({"type":"text","text":description.to_string()}));
        if kind.starts_with("image/") {
            parts.push(image_part(kind, &file.bytes));
        } else if kind == "application/pdf" && !self.reference_pdfs {
            let data = format!("data:{kind};base64,{}", Base64::encode_string(&file.bytes));
            parts.push(json!({"type":"file","file":{"filename":file.name,"file_data":data}}));
        }
        self.bytes += size;
        self.files.push((Entry { name, size }, file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_pdf_set_only_sends_references_and_preserves_every_vm_input() {
        let total = 65_745_827;
        let mut inputs = Inputs::for_turn(total, &Default::default(), true).unwrap();
        let mut parts = Vec::new();
        for index in 0..6 {
            let mut bytes = b"%PDF-1.7".to_vec();
            bytes.resize(total / 6 + usize::from(index < total % 6), index as u8);
            inputs.append(&mut parts, Input::new(format!("{index}.pdf"), bytes));
        }
        assert_eq!(inputs.bytes(), total);
        assert_eq!(inputs.iter().len(), 6);
        assert_eq!(parts.len(), 6);
        assert!(serde_json::to_vec(&parts).unwrap().len() < 4096);
        for (index, ((entry, input), part)) in inputs.iter().zip(&parts).enumerate() {
            assert_eq!(entry.size, input.bytes().len());
            assert_eq!(input.bytes().last(), Some(&(index as u8)));
            assert_eq!(part["type"], "text");
            let info: Value = serde_json::from_str(text(part, "text")).unwrap();
            assert_eq!(
                info["vm_path"],
                format!("$ZENTRALE_INPUTS/{}/{index}.pdf", index + 1)
            );
            assert!(text(&info, "instructions").contains("pdftotext"));
        }
    }

    #[test]
    fn inline_budget_is_shared_across_active_inputs_only() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE attachments(agent_id,project_id,id,metadata,bytes, UNIQUE(agent_id,id));
            CREATE VIEW active_conversations AS SELECT 'a' AS id,'' AS parent_id;",
        )
        .unwrap();
        let mut bytes = b"%PDF-1.7".to_vec();
        bytes.resize(INLINE_PDFS / 2 + 1, 0);
        let file = store(&db, "a", "file", "test.pdf", &bytes).unwrap();
        let active = json!({"active":1, "role":"user", "attachments":[file]});
        let mut previous = active.clone();
        previous["active"] = 0.into();
        let endpoint = endpoint::Endpoint::default();
        let mut history = [active.clone(), previous.clone()];
        hydrate(&db, "a", &mut history, &endpoint, false).unwrap();
        assert_eq!(history[0]["content"][1]["type"], "file");
        let mut history = [active.clone(), active, previous];
        let inputs = hydrate(&db, "a", &mut history, &endpoint, true).unwrap();
        assert_eq!(inputs.iter().len(), 2);
        assert!(serde_json::to_vec(&history).unwrap().len() < 2048);
    }

    #[test]
    fn responses_uses_vm_even_for_small_pdfs() {
        let mut endpoint = endpoint::Endpoint::default();
        endpoint.url = chatgpt::RESPONSES.into();
        let mut inputs = Inputs::for_turn(8, &endpoint, true).unwrap();
        let mut parts = Vec::new();
        inputs.append(
            &mut parts,
            Input::new("one.pdf".into(), b"%PDF-1.7".to_vec()),
        );
        assert_eq!(parts.len(), 1);
        assert!(text(&parts[0], "text").contains("vm_path"));
        assert!(Inputs::for_turn(0, &endpoint, false).is_ok());
    }

    #[test]
    fn small_pdfs_keep_native_support_and_large_ones_need_a_vm() {
        let mut parts = Vec::new();
        let mut inputs = Inputs::for_turn(INLINE_PDFS, &Default::default(), false).unwrap();
        inputs.append(
            &mut parts,
            Input::new("one.pdf".into(), b"%PDF-1.7".to_vec()),
        );
        assert_eq!(parts[1]["type"], "file");
        assert!(matches!(
            Inputs::for_turn(INLINE_PDFS + 1, &Default::default(), false),
            Err(Error::ActionRequired(_))
        ));
    }
}
