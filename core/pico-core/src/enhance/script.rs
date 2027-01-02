use super::Result;
use boa_engine::{Context, Source};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::time::Duration;

// Count dispatches on the calling test runtime. Other tests may be running
// authorized scripts concurrently on a separate thread.
#[cfg(test)]
thread_local! {
    static SCRIPT_RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn script_runs() -> u64 {
    SCRIPT_RUNS.get()
}

#[cfg(test)]
pub fn reset_script_runs() {
    SCRIPT_RUNS.set(0);
}

pub const ITEM_SCRIPT: &str = "// Define main function (script entry)\n\nfunction main(config, profileName) {\n  return config;\n}\n";
const MAX_JSON: usize = 10 * 1024 * 1024;
const MAX_LOOP: u64 = 10_000_000;
pub const SCRIPT_TIMEOUT: Duration = Duration::from_secs(3);

pub fn is_identity(script: &str) -> bool {
    let trimmed = script.trim();
    trimmed.is_empty() || trimmed == ITEM_SCRIPT.trim()
}

pub fn lowercase(config: Mapping) -> Mapping {
    let mut lowercased = Mapping::new();
    for (key, value) in config {
        let mut key = match key {
            Value::String(key) => key,
            key => {
                let Some(key) = key.as_str() else {
                    continue;
                };
                key.to_owned()
            }
        };
        key.make_ascii_lowercase();
        lowercased.insert(Value::String(key), value);
    }
    lowercased
}

fn json_size(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::String(s) => s.len() + 2,
        serde_json::Value::Object(map) => map
            .iter()
            .map(|(key, value)| key.len() + 4 + json_size(value))
            .sum(),
        serde_json::Value::Array(items) => items.iter().map(json_size).sum(),
        serde_json::Value::Number(n) => n.to_string().len(),
        serde_json::Value::Bool(_) | serde_json::Value::Null => 4,
    }
}

fn escape_name(name: &str) -> Result<String> {
    if name.len() > 1024 {
        return Err("script".into());
    }
    Ok(name
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace('\n', "\\n")
        .replace('\r', "\\r"))
}

pub fn execute(script: &str, config: Mapping, profile_name: &str) -> Result<Mapping> {
    if is_identity(script) {
        return Ok(lowercase(config));
    }
    let mut json = serde_json::to_value(&config).map_err(|_| "script")?;
    if let Some(map) = json.as_object_mut() {
        let mut lowered = serde_json::Map::with_capacity(map.len());
        for (key, value) in std::mem::take(map) {
            lowered.insert(key.to_ascii_lowercase(), value);
        }
        *map = lowered;
    }
    if json_size(&json) > MAX_JSON {
        return Err("too_large".into());
    }
    let payload = serde_json::to_string(&json).map_err(|_| "script")?;
    let escaped_name = escape_name(profile_name)?;
    let mut context = Context::default();
    context
        .runtime_limits_mut()
        .set_loop_iteration_limit(MAX_LOOP);
    let _ = context.eval(Source::from_bytes(
        "var console = Object.freeze({log(){},info(){},error(){},debug(){},warn(){},table(){}});",
    ));
    let code = format!(
        "var __pico_config__ = {payload};\n{script}\nJSON.stringify(main(__pico_config__, '{escaped_name}'))"
    );
    let result = context
        .eval(Source::from_bytes(code.as_str()))
        .map_err(|_| "script")?;
    if !result.is_string() {
        return Err("script".into());
    }
    let text = result
        .to_string(&mut context)
        .map_err(|_| "script")?
        .to_std_string()
        .map_err(|_| "script")?;
    if text.len() > MAX_JSON {
        return Err("too_large".into());
    }
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| "script")?;
    if !value.is_object() {
        return Err("script".into());
    }
    let mapping: Mapping = serde_json::from_value(value).map_err(|_| "script")?;
    Ok(lowercase(mapping))
}

#[derive(Serialize, Deserialize)]
struct WorkerRequest {
    script: String,
    config: Mapping,
    #[serde(rename = "profileName")]
    profile_name: String,
}

#[derive(Serialize, Deserialize)]
struct WorkerResponse {
    ok: bool,
    config: Option<Mapping>,
    error: Option<String>,
}

pub fn run_worker_stdio() {
    use std::io::{Read, Write};
    let mut input = String::new();
    let limit = (MAX_JSON as u64) + 1;
    let read_res = std::io::stdin().take(limit).read_to_string(&mut input);
    let response = match read_res {
        Err(_) => WorkerResponse {
            ok: false,
            config: None,
            error: Some("script".into()),
        },
        Ok(_) if input.len() > MAX_JSON => WorkerResponse {
            ok: false,
            config: None,
            error: Some("too_large".into()),
        },
        Ok(_) => match serde_json::from_str::<WorkerRequest>(&input) {
            Ok(req) => match execute(&req.script, req.config, &req.profile_name) {
                Ok(config) => WorkerResponse {
                    ok: true,
                    config: Some(config),
                    error: None,
                },
                Err(error) => WorkerResponse {
                    ok: false,
                    config: None,
                    error: Some(error),
                },
            },
            Err(_) => WorkerResponse {
                ok: false,
                config: None,
                error: Some("script".into()),
            },
        },
    };
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(&serde_json::to_vec(&response).unwrap_or_default());
    let _ = stdout.flush();
}

#[cfg(not(test))]
async fn execute_isolated(
    script: String,
    config: Mapping,
    profile_name: String,
) -> Result<Mapping> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let exe = std::env::current_exe().map_err(|_| "script")?;
    let mut child = tokio::process::Command::new(exe)
        .arg("--pico-script-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "script")?;
    let payload = serde_json::to_vec(&WorkerRequest {
        script,
        config,
        profile_name,
    })
    .map_err(|_| "script")?;
    let mut output = Vec::new();
    let read = async {
        let mut stdin = child.stdin.take().ok_or("script")?;
        stdin.write_all(&payload).await.map_err(|_| "script")?;
        drop(stdin);
        child
            .stdout
            .take()
            .ok_or("script")?
            .take((MAX_JSON + 1024) as u64)
            .read_to_end(&mut output)
            .await
            .map_err(|_| "script".to_string())?;
        if output.len() >= MAX_JSON + 1024 {
            return Err("too_large".into());
        }
        let status = child.wait().await.map_err(|_| "script".to_string())?;
        if !status.success() || output.is_empty() {
            return Err("script".into());
        }
        Ok(())
    };
    match tokio::time::timeout(SCRIPT_TIMEOUT, read).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            let _ = child.kill().await;
            return Err(err);
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err("script_timeout".into());
        }
    }
    let response: WorkerResponse = serde_json::from_slice(&output).map_err(|_| "script")?;
    if response.ok {
        response.config.ok_or_else(|| "script".into())
    } else {
        Err(response.error.unwrap_or_else(|| "script".into()))
    }
}

pub async fn execute_timed(
    script: String,
    config: Mapping,
    profile_name: String,
) -> Result<Mapping> {
    #[cfg(test)]
    {
        SCRIPT_RUNS.set(SCRIPT_RUNS.get() + 1);
        let task = tokio::task::spawn_blocking(move || execute(&script, config, &profile_name));
        match tokio::time::timeout(SCRIPT_TIMEOUT, task).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("script".into()),
            Err(_) => Err("script_timeout".into()),
        }
    }
    #[cfg(not(test))]
    {
        execute_isolated(script, config, profile_name).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_script_only_lowercases_keys() {
        let mut config = Mapping::new();
        config.insert("MiXeD".into(), true.into());
        let result = execute(ITEM_SCRIPT, config, "profile").unwrap();
        assert_eq!(result["mixed"], Value::Bool(true));
    }

    #[test]
    fn prepend_rules_script_preserves_original_order() {
        let config: Mapping = serde_yaml::from_str("rules:\n- MATCH,DIRECT\n").unwrap();
        let script = r#"
function main(config, profileName) {
  config.rules = ["DOMAIN-KEYWORD,example,DIRECT", ...(config.rules || [])];
  return config;
}
"#;
        let result = execute(script, config, "profile").unwrap();
        let rules: Vec<&str> = result["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(rules, ["DOMAIN-KEYWORD,example,DIRECT", "MATCH,DIRECT"]);
    }
}
