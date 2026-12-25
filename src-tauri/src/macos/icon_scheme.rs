use crate::state::AppState;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tauri::http::{Request, Response, StatusCode};
use tauri::{Manager, UriSchemeContext};

pub fn handle_pico_icon_request<R: tauri::Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let Some(state) = ctx.app_handle().try_state::<Arc<AppState>>() else {
        return empty_response(StatusCode::NOT_FOUND);
    };

    let raw_path = request.uri().path().trim_start_matches('/');
    let Some(safe_name) = Path::new(raw_path).file_name() else {
        return empty_response(StatusCode::BAD_REQUEST);
    };

    let full_path = state.icons_dir.join(safe_name);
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

fn empty_response(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(status).body(Vec::new()).unwrap()
}
