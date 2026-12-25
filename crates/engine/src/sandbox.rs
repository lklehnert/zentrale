//! The only workspace visible inside a conversation is its directory.
//! The script from the model travels on a descriptor, never in the launcher.
use serde_json::{json, Value};

const ROOT: &str = "/home/zentrale/project";

pub fn guest(directory: &str, operation: &str, helper: &str) -> Option<Value> {
    let digest = directory.strip_prefix("chat-")?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        || helper.contains('\0')
    {
        return None;
    }
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\"'\"'"));
    let (network, protocol, run) = match operation {
        "inspect" if !helper.is_empty() => (false, false, format!("-- {helper}")),
        "git" | "network" if !helper.is_empty() => (
            operation == "network",
            true,
            format!("-- /bin/sh -c {}", quote(helper)),
        ),
        "shell" | "attachments" if helper.is_empty() => {
            let uploads = operation == "attachments";
            let unpack = if uploads {
                "umask 077; tar -xf - -C /tmp/attachments --no-same-owner --no-same-permissions || exit 78\n"
            } else {
                ""
            };
            let script = quote(&format!("{unpack}/bin/sh /run/zentrale-command 2>&1\nprintf '\nZENTRALE_SHORT_CHAT_EXIT %s\\n' \"$?\"\n"));
            (true, uploads, format!("--ro-bind-data \"$ZENTRALE_SHORT_CHAT_SCRIPT_FD\" /run/zentrale-command -- /bin/sh -c {script}"))
        }
        _ => return None,
    };
    let (create, scratch, mounts) = if operation == "inspect" {
        ("", "", "--ro-bind . /home/zentrale/project --tmpfs /tmp")
    } else {
        (
            "mkdir -p -- \"$dir\" && ",
            "mkdir -p -- .zentrale-tmp || exit 78\n[ ! -L .zentrale-tmp/attachments ] || exit 78\n",
            "--bind . /home/zentrale/project --bind .zentrale-tmp /tmp --tmpfs /tmp/attachments",
        )
    };
    let share = if network { "--share-net " } else { "" };
    let command = format!(
        "umask 077\n\
        dir='{ROOT}/{directory}'\n\
        [ ! -L \"$dir\" ] || exit 78\n\
        {create}cd -- \"$dir\" || exit 78\n\
        [ \"$(pwd -P)\" = \"$dir\" ] || exit 78\n\
        [ ! -L .zentrale-tmp ] || exit 78\n\
        {scratch}exec /usr/bin/bwrap --unshare-all {share}--die-with-parent --new-session --clearenv \
        --ro-bind /usr /usr --ro-bind /etc /etc --ro-bind-try /opt/zentrale /opt/zentrale \
        --symlink usr/bin /bin --symlink usr/sbin /sbin --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
        --dev /dev --proc /proc --setenv HOME {ROOT} \
        --setenv PATH /usr/local/bin:/opt/zentrale/bin:{ROOT}/.local/bin:{ROOT}/.cargo/bin:/usr/bin:/bin \
        --setenv TMPDIR /tmp {mounts} --tmpfs {ROOT}/.zentrale-tmp --chdir {ROOT} {run}"
    );
    Some(json!({"command":command,"network":network,"protocolIO":protocol}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_single_chat_is_mounted_with_the_requested_access() {
        let dir = format!("chat-{}", "c".repeat(64));
        for (purpose, helper, net, io) in [
            ("inspect", "git status", false, false),
            ("git", "git 'status'", false, true),
            ("network", "exec /bin/sh -i", true, true),
            ("shell", "", true, false),
            ("attachments", "", true, true),
        ] {
            let plan = guest(&dir, purpose, helper).unwrap();
            let command = plan["command"].as_str().unwrap();
            assert_eq!(plan["network"], net);
            assert_eq!(plan["protocolIO"], io);
            assert_eq!(command.contains("--share-net"), net);
            assert_eq!(command.contains("--ro-bind . "), purpose == "inspect");
            assert_eq!(command.contains("mkdir"), purpose != "inspect");
            assert_eq!(command.contains("tar -xf"), purpose == "attachments");
            assert_eq!(command.contains("SCRIPT_FD"), helper.is_empty());
            assert!(command.contains("--unshare-all") && command.contains("--clearenv"));
            assert!(command.contains(&format!("'{ROOT}/{dir}'")));
        }
        for bad in [
            dir.to_uppercase(),
            dir.replace('c', "/"),
            format!("{dir}/.."),
            dir[1..].into(),
        ] {
            assert!(guest(&bad, "shell", "").is_none());
        }
        assert!(guest(&dir, "shell", "ignored script").is_none());
        assert!(guest(&dir, "network", "a\0b").is_none());
        assert!(guest(&dir, "unknown", "").is_none());
    }
}
