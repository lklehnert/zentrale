use crate::{Error, Result, workspace::Group};
use std::{env, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

const FAILED: &str = "Die Textschicht des PDFs konnte nicht gelesen werden.";
const TOO_LARGE: &str = "Der PDF-Text überschreitet das Größenlimit.";

pub(super) async fn extract(bytes: &[u8], limit: usize) -> Result<String> {
    let mut command = Command::new("pdftotext");
    command
        .env_clear()
        .env("LANG", "C.UTF-8")
        .env(
            "PATH",
            env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()),
        )
        .args(["-layout", "-enc", "UTF-8", "-", "-"]);
    zentrale_worker::egress::Egress::Offline
        .enforce(command.as_std_mut())
        .map_err(|_| FAILED)?;
    let mut process = Group::start(command, None, FAILED)?;
    let mut stdin = process.0.stdin.take().ok_or(Error::Internal)?;
    let stdout = process.0.stdout.take().ok_or(Error::Internal)?;
    timeout(Duration::from_secs(30), async {
        let write = async move { stdin.write_all(bytes).await.map_err(|_| FAILED) };
        let read = async {
            let mut output = Vec::new();
            stdout
                .take((limit + 1) as u64)
                .read_to_end(&mut output)
                .await
                .map_err(|_| FAILED)?;
            if output.len() > limit {
                return Err(TOO_LARGE);
            }
            String::from_utf8(output).map_err(|_| FAILED)
        };
        let (_, text) = tokio::try_join!(write, read)?;
        if !process.0.wait().await.map_err(|_| FAILED)?.success() {
            return Err(FAILED);
        }
        Ok(text)
    })
    .await
    .map_err(|_| FAILED)?
    .map_err(Into::into)
}
