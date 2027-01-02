use crate::state::AppState;
use std::fs;
use std::path::{Component, Path};
use std::sync::Arc;
use tauri::http::{Request, Response, StatusCode};
use tauri::{Manager, UriSchemeContext, UriSchemeResponder};

fn safe_icon_name(uri_path: &str) -> Option<&str> {
    let trimmed = uri_path.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains(['/', '\\', '\0']) {
        return None;
    }
    let mut components = Path::new(trimmed).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Some(trimmed),
        _ => None,
    }
}

fn read_icon_response(full_path: &Path) -> Response<Vec<u8>> {
    let Ok(bytes) = fs::read(full_path) else {
        return empty_response(StatusCode::NOT_FOUND);
    };

    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "image/png")
        .header("Cache-Control", "public, max-age=86400")
        .header("Access-Control-Allow-Origin", "*")
        .body(bytes)
        .unwrap_or_else(|_| empty_response(StatusCode::INTERNAL_SERVER_ERROR))
}

#[cfg(test)]
fn resolve_icon_response(icons_dir: &Path, uri_path: &str) -> Response<Vec<u8>> {
    let Some(safe_name) = safe_icon_name(uri_path) else {
        return empty_response(StatusCode::BAD_REQUEST);
    };
    read_icon_response(&icons_dir.join(safe_name))
}

pub fn handle_pico_icon_request<R: tauri::Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let Some(state) = ctx.app_handle().try_state::<Arc<AppState>>() else {
        responder.respond(empty_response(StatusCode::NOT_FOUND));
        return;
    };

    let Some(safe_name) = safe_icon_name(request.uri().path()) else {
        responder.respond(empty_response(StatusCode::BAD_REQUEST));
        return;
    };

    let full_path = state.icons_dir.join(safe_name);
    tauri::async_runtime::spawn_blocking(move || {
        responder.respond(read_icon_response(&full_path));
    });
}

fn empty_response(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(status).body(Vec::new()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn icon_scheme_rejects_invalid_or_traversal_paths() {
        let dir = tempdir().unwrap();
        for bad in [
            "",
            "/",
            "/.",
            "/..",
            "/../etc/passwd",
            "/sub/icon.png",
            "/..\\secret.png",
            "/foo\0bar.png",
        ] {
            let resp = resolve_icon_response(dir.path(), bad);
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "path: {bad:?}");
            assert!(resp.body().is_empty());
        }
    }

    #[test]
    fn icon_scheme_returns_not_found_for_missing_file() {
        let dir = tempdir().unwrap();
        let resp = resolve_icon_response(dir.path(), "/nonexistent.png");
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert!(resp.body().is_empty());
    }

    #[test]
    fn icon_scheme_serves_valid_png_with_cache_headers() {
        let dir = tempdir().unwrap();
        let png_bytes = b"\x89PNG\r\n\x1a\nfake-icon-payload".to_vec();
        fs::write(dir.path().join("abc123.png"), &png_bytes).unwrap();

        let resp = resolve_icon_response(dir.path(), "/abc123.png");
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("Content-Type").unwrap(), "image/png");
        assert_eq!(
            resp.headers().get("Cache-Control").unwrap(),
            "public, max-age=86400"
        );
        assert_eq!(
            resp.headers().get("Access-Control-Allow-Origin").unwrap(),
            "*"
        );
        assert_eq!(resp.body(), &png_bytes);
    }
}
