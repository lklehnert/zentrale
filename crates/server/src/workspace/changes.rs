//! Proposals are inert transcript data. Only an authenticated owner can
//! publish the exact reviewed diff to a new branch, never to the default ref.
use super::*;

const CHANGED: &str = "Die Quelle hat sich geändert. Bitte einen neuen Vorschlag erstellen.";
const BAD_PATCH: &str = "Der Patch ist ungültig oder passt nicht zum aktuellen Stand.";
const DENIED: &str = "Für diese Git-Quelle ist kein Push freigegeben.";

impl Tree {
    async fn output(&self, args: &[&str], input: &[u8]) -> Result<String> {
        let mut git = self.git();
        git.args(args);
        let bytes = run(git, input, MAX_OUTPUT, BAD_PATCH).await?;
        String::from_utf8(bytes).map_err(|_| BAD_PATCH.into())
    }

    async fn apply(&self, patch: &str) -> Result<Value> {
        // All operations use a temporary index. Never materialize repository paths.
        self.output(&["read-tree", "HEAD"], &[]).await?;
        self.output(
            &["apply", "--cached", "--whitespace=nowarn", "-"],
            patch.as_bytes(),
        )
        .await?;
        let raw = self
            .output(&["diff", "--cached", "--raw", "--no-renames", "HEAD"], &[])
            .await?;
        if raw.is_empty()
            || !raw.lines().all(|line| {
                let mut fields = line.trim_start_matches(':').split(' ');
                (0..2).all(|_| matches!(fields.next(), Some("000000" | "100644" | "100755")))
            })
        {
            return Err(BAD_PATCH.into());
        }
        let diff = self
            .output(
                &[
                    "diff",
                    "--cached",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-renames",
                    "--full-index",
                    "HEAD",
                ],
                &[],
            )
            .await?;
        if diff
            .lines()
            .any(|l| l.starts_with("Binary files ") || l.starts_with("GIT binary patch"))
            || diff
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(BAD_PATCH.into());
        }
        let base = self.output(&["rev-parse", "HEAD"], &[]).await?;
        let tree = self.output(&["write-tree"], &[]).await?;
        Ok(json!({"base":base.trim(),"tree":tree.trim(),"patch":diff}))
    }
}

impl Grant {
    pub fn proposals(&self, db: &Connection) -> Result<Value> {
        self.check(db)?;
        let changes = chat::rows(
            db,
            "SELECT data FROM transcript WHERE parent_id=? AND kind='file_change'
            AND data->>'proposal'=1 ORDER BY rowid DESC LIMIT 20",
            [&self.agent],
        )?;
        let mut items = Vec::new();
        for change in changes {
            if let Some(i) = self
                .urls
                .iter()
                .position(|u| accounts::digest(u) == change["origin"])
            {
                let mut item = chat::project(&change, "id patch base branch");
                item["url"] = json!(self.urls[i]);
                item["writable"] = json!(self.writable[i]);
                items.push(item);
            }
        }
        Ok(json!({"repositoryChanges":items}))
    }

    pub(super) async fn propose(&self, tree: &Tree, q: &Query) -> Result<Value> {
        let mut change = tree.apply(&q.patch).await?;
        change["origin"] = accounts::digest(&self.urls[q.source - 1]).into();
        change["path"] = "Git".into();
        change["kind"] = "modified".into();
        change["proposal"] = true.into();
        change["branch"] = format!("zentrale/{}", id()?).into();
        Ok(json!({"revision":tree.revision,"proposal":change}))
    }

    pub async fn publish(&self, app: &App, headers: &HeaderMap, args: &Value) -> Result<Value> {
        let message = text(args, "message").trim();
        if message.is_empty() || message.len() > 4000 || message.contains('\0') {
            return Err("Bitte eine Commit-Nachricht eingeben.".into());
        }
        let (change, identity) = {
            let store = app.store()?;
            let db = &store.db;
            self.check(db)?;
            let change: Value = db
                .query_row(
                    "SELECT data FROM transcript WHERE parent_id=? AND kind='file_change'
                AND id=? AND data->>'proposal'=1",
                    params![self.agent, text(args, "change")],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(DENIED)?;
            (change, accounts::identity(db, &self.owner)?)
        };
        let url = text(args, "url");
        let index = self.urls.iter().position(|u| u == url).ok_or(DENIED)?;
        if !self.writable[index]
            || transport::origin(url, true)?.is_none()
            || accounts::digest(url) != change["origin"]
            || args["branch"] != change["branch"]
        {
            return Err(DENIED.into());
        }
        let (name, email) = (text(&identity, "name"), text(&identity, "email"));
        if name.is_empty() || email.is_empty() {
            return Err("Bitte zuerst die Git-Identität einrichten.".into());
        }
        let tree = self.fetch(app, index + 1).await?;
        if tree.output(&["rev-parse", "HEAD"], &[]).await?.trim() != change["base"] {
            return Err(CHANGED.into());
        }
        let staged = tree.apply(text(&change, "patch")).await?;
        if staged["tree"] != change["tree"] || staged["patch"] != change["patch"] {
            return Err(CHANGED.into());
        }
        let mut commit = tree.git();
        for role in ["AUTHOR", "COMMITTER"] {
            commit
                .env(format!("GIT_{role}_NAME"), name)
                .env(format!("GIT_{role}_EMAIL"), email);
        }
        commit.args([
            "commit-tree",
            text(&staged, "tree"),
            "-p",
            "HEAD",
            "-F",
            "-",
        ]);
        let output = run(commit, message.as_bytes(), 68, BAD_PATCH).await?;
        let hash = std::str::from_utf8(&output)
            .map_err(|_| Error::Internal)?
            .trim();
        let branch = text(&change, "branch");
        if !branch
            .strip_prefix("zentrale/")
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(DENIED.into());
        }
        let reference = format!("refs/heads/{branch}");
        let mut push = tree.git();
        push.env("GIT_ALLOW_PROTOCOL", "ssh")
            .env("GIT_SSH_VARIANT", "ssh")
            .env("GIT_SSH_COMMAND", tree.ssh.as_ref().ok_or(DENIED)?)
            .args([
                "push",
                "--quiet",
                "--no-verify",
                &format!("--force-with-lease={reference}:"),
                "--",
                url,
                &format!("{hash}:{reference}"),
            ]);
        {
            let store = app.store()?;
            let user = app.require(&store.db, headers)?;
            if user["id"] != self.owner || accounts::identity(&store.db, &self.owner)? != identity {
                return Err(DENIED.into());
            }
            self.check(&store.db)?;
            tree.dir.check_pins(
                &store.db,
                &self.owner,
                &transport::origin(url, true)?.ok_or(DENIED)?,
            )?;
        }
        run(
            push,
            &[],
            1024,
            "Push fehlgeschlagen. Zielbranch und Schreibrecht prüfen.",
        )
        .await?;
        Ok(json!({"publishRepositoryChange":{"branch":branch,"commit":hash}}))
    }
}
