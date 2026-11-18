//! `pointman-node bench`: how long a request through the node takes, one after another, so it can be
//! put beside today's `mb mcp`. With `--startup`, how long `pointman-node mcp` takes from launch to
//! answering `initialize` instead.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::time::Instant;

use crate::ipc::UnixStream;
use crate::relay::base_headers;

fn params(method: &str) -> Value {
    if method == "initialize" {
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": "pointman-node-bench", "version": env!("CARGO_PKG_VERSION")}})
    } else {
        json!({})
    }
}

/// N requests through the socket, one after another (plus one first, not counted, to warm up).
async fn through_socket(socket: &Path, n: usize, method: &str) -> Result<Vec<Duration>> {
    let s = UnixStream::connect(socket).await.with_context(|| format!("connecting to {}", socket.display()))?;
    let (r, mut w) = s.into_split();
    let mut lines = BufReader::new(r).lines();
    let headers = base_headers();
    let mut times = Vec::with_capacity(n);
    for i in 0..=n {
        let line = json!({"id": i, "headers": headers,
                          "body": {"jsonrpc": "2.0", "id": i, "method": method, "params": params(method)}})
        .to_string()
            + "\n";
        let t = Instant::now();
        w.write_all(line.as_bytes()).await?;
        let Some(answer) = lines.next_line().await? else { bail!("the node closed the socket") };
        let took = t.elapsed();
        let v: Value = serde_json::from_str(&answer)?;
        let status = v["status"].as_u64().unwrap_or(0);
        if !(200..300).contains(&status) {
            bail!("request {i}: status {status}: {}", v["error"].as_str().unwrap_or(""));
        }
        if v["body"].get("error").is_some() {
            bail!("request {i}: core answered an error: {}", v["body"]["error"]);
        }
        if i > 0 {
            times.push(took);
        }
    }
    Ok(times)
}

/// N launches of `pointman-node mcp`, each timed from launch to its answer to `initialize`.
async fn startup(socket: &Path, n: usize) -> Result<Vec<Duration>> {
    let exe = std::env::current_exe()?;
    let init =
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params("initialize")}).to_string() + "\n";
    let mut times = Vec::with_capacity(n);
    for _ in 0..n {
        let t = Instant::now();
        let mut child = tokio::process::Command::new(&exe)
            .arg("mcp")
            .arg("--socket")
            .arg(socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped");
        stdin.write_all(init.as_bytes()).await?;
        let mut out = BufReader::new(child.stdout.take().expect("piped")).lines();
        let Some(answer) = out.next_line().await? else { bail!("pointman-node mcp said nothing") };
        let took = t.elapsed();
        let v: Value = serde_json::from_str(&answer)?;
        if v.get("result").is_none() {
            bail!("initialize: {answer}");
        }
        drop(stdin);
        child.wait().await?;
        times.push(took);
    }
    Ok(times)
}

pub fn summary(times: &mut [Duration]) -> String {
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let at = |q: f64| times[((times.len() as f64 - 1.0) * q).round() as usize];
    let mean = times.iter().map(|d| ms(*d)).sum::<f64>() / times.len() as f64;
    format!(
        "n={}  min {:.2} ms  median {:.2} ms  p90 {:.2} ms  max {:.2} ms  mean {:.2} ms",
        times.len(),
        ms(times[0]),
        ms(at(0.5)),
        ms(at(0.9)),
        ms(times[times.len() - 1]),
        mean
    )
}

pub async fn run(socket: PathBuf, n: usize, method: String, launch: bool) -> Result<()> {
    if n == 0 {
        bail!("--n must be at least 1");
    }
    let (what, mut times) = if launch {
        ("pointman-node mcp: launch to initialize answered".to_string(), startup(&socket, n).await?)
    } else {
        (format!("{method} through {}", socket.display()), through_socket(&socket, n, &method).await?)
    };
    println!("{what}\n{}", summary(&mut times));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_picks_quantiles() {
        let mut t: Vec<Duration> = (1..=10).rev().map(Duration::from_millis).collect();
        let s = summary(&mut t);
        assert!(s.starts_with("n=10  min 1.00 ms  median 6.00 ms  p90 9.00 ms  max 10.00 ms"), "{s}");
    }
}
