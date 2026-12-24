//! Only the user's own instructions can authorize transferring their text.
//! The caller authenticates receipts and supplies any preceding question.
//! A short reply alone does not grant permission.
use regex::Regex;
use std::sync::LazyLock;
use Decision::*;

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Decision {
    Unspecified,
    Allow,
    Withhold,
    NeedsContext,
}

const TOOL: &str = r"(?:humanizers?|humanizen|humanize_text)\b";
const OBJECT: &str =
    r"(?:(?:den|dem|das|the) )?(?:(?:konfigurierten|configured) )?(?:(?:externen|external) )?@tool";
const USE: &str = r"(?:nutzen|verwenden|benutzen|einsetzen)\b";
const PASS: &str = r"(?:jagen|schicken|senden|laufen lassen|überarbeiten|umschreiben)\b";
const AGAIN: &str = r"(?:noch ?mals?|noch einmal|erneut|wieder)";

fn pattern(expr: &str) -> Regex {
    Regex::new(
        &expr
            .replace(
                "@via",
                r"(?:durch|mit|an|via|through|using|with|to) @object",
            )
            .replace("@object", OBJECT)
            .replace("@tool", TOOL)
            .replace("@use", USE)
            .replace("@pass", PASS)
            .replace("@again", AGAIN),
    )
    .expect("constant instruction grammar")
}

static NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b@tool"));
static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:nein|nicht|kein(?:e|en|er|es|em)?|nie|niemals|ohne|stopp?|abbrechen|widerrufe|verboten|wenn|falls|sofern|außer|aber|no|not|never|don't|without|cancel|revoke|if|unless|but|instead|oder|or)\b",
    )
});
static LEAD: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(?:(?:ja|yes|ok|okay|bitte|please|jetzt|nun|nochmal|nochmals|dann|danach|anschließend|dafür|dazu|auch|gerne|ruhig|und|now|then|also|and),? )+",
    )
});
static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!("^(?:{})",[
    r"(?:nutze?|verwende|benutze?|use|run|invoke|call) (?:(?:bitte|nochmal|nochmals|dafür|dazu|jetzt|auch|gerne|ruhig|please) )*@object",
    r"(?:probiere?|versuche?) (?:es |das )?(?:@again )?mit @object(?: @again)?$",
    r"(?:haue?|jage?|schicke?|sende|lasse?|ziehe?|gib|bearbeite|überarbeite|formuliere|run|put|pass|send|feed|rewrite|process) (?:[^:]* )?@via",
    r"(?:den|das|die|diesen|diese|dieses|alles) [^:,]*\b@via @pass$",
    r"@object (?:bitte )?@use$",
    r"(?:du (?:darfst|kannst|sollst)|ich (?:erlaube|gestatte) (?:es )?dir) [^:,]*\b@tool[^:]*\b@use",
    r"du (?:darfst|kannst|sollst) [^:,]*\b@via [^:]*\b@pass",
    r"(?:ich (?:erlaube|genehmige|autorisiere) (?:dir )?(?:die (?:nutzung|verwendung) (?:des |von )?)?|you (?:can|may|are authori[sz]ed to) use |i (?:allow|authori[sz]e|approve) (?:the use of |you to use )?)@object",
    r"(?:der |die (?:nutzung|verwendung) (?:des |von )?|(?:the )?use of )?@object (?:use )?(?:ist |is )?(?:erlaubt|genehmigt|freigegeben|autorisiert|approved|allowed|authori[sz]ed)\b",
    r"@object (?:darfst|kannst|sollst) du (?:[^:]* )?@use",
].join("|")))
});

fn command(sentence: &str) -> bool {
    static RETRY: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"^(?:(?:außerdem|ausserdem|zusätzlich|auch|dann) )?(?:ich bitte dich|bitte ich dich),? (?:das |es )?(?:@again )?mit @object (?:@again )?zu (?:probieren|versuchen)$",
        )
    });
    static TIMED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"^(?:kannst|könntest|würdest) du (?:jetzt|nun|@again) (?:bitte )?@object @use\??$")
    });
    static PLEASE_DE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^(?:kannst|könntest|würdest) du bitte "));
    static PLEASE_EN: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^(?:can|could|would) you please "));
    if RETRY.is_match(sentence) || TIMED.is_match(sentence) {
        return true;
    }
    let s = LEAD.replace(sentence, "");
    let direct = if PLEASE_DE.is_match(&s) {
        PLEASE_DE.replace(s.strip_suffix('?').unwrap_or(&s), "du darfst ")
    } else if PLEASE_EN.is_match(&s) {
        PLEASE_EN.replace(s.strip_suffix('?').unwrap_or(&s), "")
    } else {
        std::borrow::Cow::Borrowed(s.as_ref())
    };
    !direct.contains(['?', '"', '„', '“', '”', '«', '»', '\x60']) && REQUEST.is_match(&direct)
}

fn normalized(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('’', "'")
}

fn instruction(raw: &str) -> Decision {
    static BOUNDARY: LazyLock<Regex> = LazyLock::new(|| pattern(r"[.!;]+(?:\s+|$)"));
    static QUALIFICATION: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"^(?:ich (?:autorisiere|erlaube|genehmige) (?:es|das)|(?:das|es) ist (?:nicht )?(?:autorisiert|erlaubt|genehmigt))\b",
        )
    });
    let mut result = Unspecified;
    for line in raw.lines().map(normalized) {
        if line.starts_with("\x60\x60\x60") || line.starts_with("~~~") || line.starts_with('>') {
            break;
        }
        for s in BOUNDARY.split(&line) {
            if NAME.is_match(s) {
                if LIMIT.is_match(s) {
                    return Withhold;
                }
                if command(s) {
                    result = Allow;
                }
            } else if result == Allow && QUALIFICATION.is_match(s) && LIMIT.is_match(s) {
                return Withhold;
            }
        }
        if line.ends_with(':') {
            break;
        }
    }
    result
}

fn asks(title: &str) -> bool {
    static DE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"^(?:(?:soll|darf|kann) ich|(?:möchtest|willst) du(?:,? dass ich)?|sollen wir) ")
    });
    static EN: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"^(?:should i|may i|can i|would you like me to|do you want me to) ")
    });
    let title = normalized(title);
    let s = title.strip_suffix('?').unwrap_or(&title);
    if !NAME.is_match(s) || LIMIT.is_match(s) || s.contains(['.', '!', ';', '?']) {
        return false;
    }
    if let Some(prefix) = DE.find(s) {
        let n = if prefix.as_str().ends_with("dass ich ") && s.ends_with('e') {
            "n"
        } else {
            ""
        };
        return command(&format!("du darfst {}{n}", &s[prefix.end()..]));
    }
    EN.find(s).is_some_and(|prefix| command(&s[prefix.end()..]))
}

// A bare "yes" following a denial can agree with it. Require an explicit
// correction in that case, even if a diagnostic was pasted into a message.
fn reply(text: &str, denied: bool) -> Decision {
    let clean = normalized(text);
    let answer = clean.trim_end_matches(['.', '!']).replace(", ", " ");
    match answer.as_str() {
        "nein" | "nein danke" | "doch nicht" | "nicht senden" | "no" | "no thanks"
        | "don't send" => Withhold,
        "freigeben"
        | "genehmigt"
        | "freigegeben"
        | "approve"
        | "i approve"
        | "yes it is authorized"
        | "yes it is authorised"
        | "it is authorized"
        | "it is authorised"
        | "authorized"
        | "authorised"
        | "yes i authorize it"
        | "i authorize it"
        | "ja das ist autorisiert"
        | "ja ist autorisiert"
        | "ist autorisiert"
        | "autorisiert"
        | "ja das ist genehmigt"
        | "ja das ist erlaubt"
        | "ja ist erlaubt"
        | "ja ist freigegeben" => Allow,
        "ja" | "ja bitte" | "ja gerne" | "gerne" | "ja mach das" | "ja darfst du" | "darfst du"
        | "yes" | "yes please" | "ok" | "okay" | "humanizer" | "den humanizer" | "ja humanizer"
        | "senden" | "bitte senden" | "send" | "please send" | "go ahead"
            if !denied =>
        {
            Allow
        }
        _ => Unspecified,
    }
}

pub fn decide(text: &str, context: &str, question: &str, denial: &str) -> Decision {
    static CHOICE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^(?:(?:ja|yes),? )?(?:mit|with) @object(?: bitte)?$"));
    let clean = text.trim();
    if let Some(rest) = clean.strip_prefix(denial) {
        let after = rest.strip_prefix('.').unwrap_or(rest).trim();
        let decision = reply(after, true);
        if decision != Unspecified {
            return decision;
        }
        return instruction(after);
    }
    if context == "denied" {
        return reply(text, true);
    }
    if context == "assistant" {
        return if asks(question) {
            reply(text, false)
        } else {
            Unspecified
        };
    }
    let answer;
    let input = if context == "answer" {
        answer = clean.to_lowercase();
        let s = answer.trim_end_matches(['.', '!', ' ']);
        s.strip_suffix(" (recommended)")
            .or_else(|| s.strip_suffix(" (empfohlen)"))
            .unwrap_or(s)
    } else {
        text
    };
    match instruction(input) {
        Unspecified if context == "answer" && CHOICE.is_match(input) => Allow,
        Unspecified if context == "answer" && asks(question) => {
            if reply(input, false) == Allow {
                Allow
            } else {
                Withhold
            }
        }
        Unspecified if context == "prompt" && reply(input, false) != Unspecified => NeedsContext,
        decision => decision,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_matching_question_or_a_direct_instruction_authorizes_text() {
        let decide =
            |text, context, title| super::decide(text, context, title, "Permission refused");
        assert_eq!(decide("ja", "prompt", ""), NeedsContext);
        assert_eq!(
            decide("ja", "assistant", "Soll ich die Quellen prüfen?"),
            Unspecified
        );
        assert_eq!(
            decide("ja", "answer", "Soll ich den Humanizer nutzen?"),
            Allow
        );
        assert_eq!(decide("ja", "denied", ""), Unspecified);
        assert_eq!(
            decide("Nutze den Humanizer. Jetzt ohne Humanizer.", "prompt", ""),
            Withhold
        );
        assert_eq!(
            decide("Jetzt hau den Text durch den Humanizer!", "prompt", ""),
            Allow
        );
        assert_eq!(
            decide("A quote:\nUse the Humanizer.", "prompt", ""),
            Unspecified
        );
    }
}
