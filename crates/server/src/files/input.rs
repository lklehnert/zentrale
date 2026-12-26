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
        if kind == "text/plain" {
            description["content"] = std::str::from_utf8(&file.bytes).unwrap().into();
        }
        parts.push(json!({"type":"text","text":description.to_string()}));
        if kind.starts_with("image/") {
            let data = format!("data:{kind};base64,{}", Base64::encode_string(&file.bytes));
            parts.push(json!({"type":"image_url","image_url":{"url":data}}));
        } else if kind == "application/pdf" {
            let data = format!("data:{kind};base64,{}", Base64::encode_string(&file.bytes));
            parts.push(json!({"type":"file","file":{"filename":file.name,"file_data":data}}));
        }
        self.bytes += size;
        self.files.push((Entry { name, size }, file));
    }
}
