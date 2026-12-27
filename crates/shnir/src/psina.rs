//! One private bounded request at a time from the server's parent process.
//! EOF also stops the native listener. This channel has the authority of the
//! data-directory owner and must never be exposed as an HTTP or MCP method.
use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

pub async fn run(app: &App) -> Result<()> {
    let mut input = BufReader::new(tokio::io::stdin());
    let mut output = tokio::io::stdout();
    loop {
        let mut line = Vec::new();
        if (&mut input)
            .take(65537)
            .read_until(b'\n', &mut line)
            .await?
            == 0
        {
            break;
        }
        ensure!(
            line.len() <= 65536 && line.ends_with(b"\n"),
            "invalid frame"
        );
        let value: V = serde_json::from_slice(&line).unwrap_or_default();
        let action = value["op"].as_str().unwrap_or_default();
        let reply = match app.psina(action, &value["input"]).await {
            Ok(data) => json!({"ok":true,"data":data}),
            Err(_) => json!({"ok":false,"error":"denied"}),
        };
        output.write_all(&serde_json::to_vec(&reply)?).await?;
        output.write_all(b"\n").await?;
        output.flush().await?;
    }
    Ok(())
}
