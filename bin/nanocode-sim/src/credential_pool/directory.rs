use std::{
    fs,
    os::unix::fs::{DirBuilderExt as _, symlink},
    path::Path,
    sync::Arc,
};

use nanocode::codex::{OpenAiAuth, OpenAiAuthError};

use super::{ClaudeClient, ClaudeError, Clock, Ended, epoch, fnv, request};

pub(super) fn check(seed: u64, clock: &Arc<Clock>, digest: u64) -> Result<u64, String> {
    let root =
        std::env::temp_dir().join(format!("nanocode-sim-auth-{}-{seed}", std::process::id()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .map_err(|error| format!("create subscription directory: {error}"))?;
    let (ended, result) = epoch(seed, clock, "subscription files", refuse_links(&root));
    fs::remove_dir_all(&root).map_err(|error| format!("remove subscription directory: {error}"))?;
    match (ended, result) {
        (Ended::Finished, Some(Ok(()))) => Ok(fnv(digest, b"subscription_files")),
        (_, Some(Err(error))) => Err(error),
        _ => Err(format!(
            "subscription file checks did not finish: {ended:?}"
        )),
    }
}

async fn refuse_links(root: &Path) -> Result<(), String> {
    let io = |error: std::io::Error| format!("subscription fixture: {error}");
    let source = root.join("invalid");
    fs::write(&source, b"{").map_err(io)?;
    symlink(&source, root.join("auth.json")).map_err(io)?;
    match OpenAiAuth::chatgpt_in(root).snapshot().await {
        Err(OpenAiAuthError::Unavailable(reason))
            if reason.contains("original ChatGPT login files") => {}
        _ => return Err("Codex must reject a linked auth.json before parsing it".to_owned()),
    }
    for (file, reason) in [
        ("claude.json", "original Claude login files"),
        (".credentials.json", "original Claude Code login file"),
    ] {
        let path = root.join(file);
        symlink(&source, &path).map_err(io)?;
        match ClaudeClient::subscription_in(root).create(&request()).await {
            Err(ClaudeError::AuthUnavailable(error)) if error.reason().contains(reason) => {}
            _ => {
                return Err(format!(
                    "Claude must reject a linked {file} before parsing it"
                ));
            }
        }
        fs::remove_file(path).map_err(io)?;
    }
    Ok(())
}
