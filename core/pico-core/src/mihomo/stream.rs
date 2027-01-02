use url::Url;

pub fn build_ws_url(controller_url: &str, endpoint: &str, secret: &str) -> Result<String, String> {
    let base = controller_url.trim().trim_end_matches('/');
    let ws_base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        format!("ws://{base}")
    };

    let full = format!("{ws_base}/{}", endpoint.trim_start_matches('/'));
    let mut parsed = Url::parse(&full).map_err(|e| e.to_string())?;
    if !secret.is_empty() {
        parsed.query_pairs_mut().append_pair("token", secret);
    }
    Ok(parsed.to_string())
}
