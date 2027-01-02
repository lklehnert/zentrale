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

#[derive(Default)]
pub struct Inputs {
    files: Vec<(Entry, Input)>,
    bytes: usize,
}

impl Inputs {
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
        description["size"] = size.into();
        description["mime_type"] = kind.into();
        if kind == "application/pdf" {
            description["instructions"] = r#"Use run_shell and pdfinfo to inspect this PDF. Extract relevant pages with pdftotext -layout -f N -l M "<vm_path>" - using the path above. Use OCR for scans if needed. Avoid printing the entire document."#.into();
        }
        parts.push(json!({"type":"text","text":description.to_string()}));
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
        let mut inputs = Inputs::default();
        let mut parts = Vec::new();
        for index in 0..6 {
            let mut bytes = b"%PDF-1.7".to_vec();
            bytes.resize(total / 6 + usize::from(index < total % 6), index as u8);
            inputs.append(&mut parts, Input::new(format!("{index}.pdf"), bytes));
        }
        assert_eq!(inputs.bytes, total);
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
    fn only_active_attachments_enter_the_vm_and_only_references_reach_the_model() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE attachments(agent_id,project_id,id,metadata,bytes, UNIQUE(agent_id,id));
            CREATE VIEW active_conversations AS SELECT 'a' AS id,'' AS parent_id;",
        )
        .unwrap();
        let cases: &[(&str, &[u8], &str)] = &[
            ("small.pdf", b"%PDF-1.7\nsecret", "application/pdf"),
            ("photo.png", b"\x89PNG\r\n\x1a\nsecret", "image/png"),
            ("text.txt", b"secret", "text/plain"),
            ("empty.txt", b"", "text/plain"),
            ("data.zip", b"PK\x03\x04secret", "application/zip"),
            ("other.bin", b"\0secret", "application/octet-stream"),
        ];
        let files = cases
            .iter()
            .enumerate()
            .map(|(i, (name, bytes, _))| store(&db, "a", &i.to_string(), name, bytes).unwrap())
            .collect::<Vec<_>>();
        let mut previous =
            json!({"active":0,"role":"user","content":"earlier","attachments":[files[1]]});
        let mut history = [
            json!({"active":1,"role":"user","content":"inspect","attachments":files}),
            previous.clone(),
        ];
        let inputs = hydrate(&db, "a", &mut history, true).unwrap();
        assert_eq!(history[1], json!({"role":"user","content":"earlier"}));
        assert!(history[0].get("attachments").is_none());
        let parts = history[0]["content"].as_array().unwrap();
        assert_eq!(parts[0], json!({"type":"text","text":"inspect"}));
        assert_eq!(parts.len(), cases.len() + 1);
        assert_eq!(inputs.iter().len(), cases.len());
        for (i, ((entry, input), &(name, bytes, kind))) in inputs.iter().zip(cases).enumerate() {
            assert!(entry.valid());
            assert_eq!(entry.name, name);
            assert_eq!(input.bytes(), bytes);
            let part = &parts[i + 1];
            assert_eq!(part["type"], "text");
            let info: Value = serde_json::from_str(text(part, "text")).unwrap();
            assert_eq!(info["filename"], name);
            assert_eq!(
                info["vm_path"],
                format!("$ZENTRALE_INPUTS/{}/{name}", i + 1)
            );
            assert_eq!(info["size"], bytes.len());
            assert_eq!(info["mime_type"], kind);
            assert!(info.get("content").is_none());
        }
        let request = json!(history).to_string();
        for forbidden in ["secret", "base64", "image_url", "file_data"] {
            assert!(!request.contains(forbidden));
        }

        // A follow-up without new files still works after detaching the VM.
        let inputs = hydrate(&db, "a", std::slice::from_mut(&mut previous), false).unwrap();
        assert_eq!(inputs.iter().len(), 0);
        assert_eq!(previous, history[1]);
        for file in files {
            let mut pending = [json!({"active":1,"role":"user","content":"","attachments":[file]})];
            assert!(matches!(
                hydrate(&db, "a", &mut pending, false),
                Err(Error::ActionRequired(VM_REQUIRED))
            ));
            let inputs = hydrate(&db, "a", &mut pending, true).unwrap();
            assert_eq!(inputs.iter().len(), 1);
            assert_eq!(pending[0]["content"].as_array().unwrap().len(), 1);
        }
    }
}
