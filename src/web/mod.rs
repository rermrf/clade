//! Localhost is a browser secure context. No proxy or arbitrary Host support.
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use clade_store::{Error, Store, identity::Request};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;

#[derive(Clone)]
struct Site {
    host: String,
    origin: String,
    permits: Arc<Semaphore>,
}

fn fail(code: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error":code}))).into_response()
}

async fn guard(State(site): State<Site>, req: axum::extract::Request, next: Next) -> Response {
    let allowed = {
        let valid = |key| req.headers().get(key).and_then(|v| v.to_str().ok());
        if req.uri().path() == "/device" {
            req.method() == "POST"
                && !req.headers().contains_key(header::ORIGIN)
                && !req.headers().contains_key(header::COOKIE)
                && valid(header::CONTENT_TYPE) == Some("application/json")
        } else {
            valid(header::HOST) == Some(site.host.as_str())
                && (req.method() != "POST"
                    || (valid(header::ORIGIN) == Some(site.origin.as_str())
                        && valid(header::CONTENT_TYPE) == Some("application/json")))
        }
    };
    if !allowed {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(mut reply) = tokio::time::timeout(Duration::from_secs(30), next.run(req)).await else {
        return StatusCode::REQUEST_TIMEOUT.into_response();
    };
    let headers = reply.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static("default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    reply
}

async fn device(State(site): State<Site>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(input) = serde_json::from_slice::<clade_engine::device::Request>(&body) else {
        return fail("invalid_input");
    };
    if serde_json::from_slice::<Value>(&body).ok() != Some(json!(input)) {
        return fail("invalid_input");
    }
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::to_owned)
    else {
        return fail("unauthorized");
    };
    let Ok(permit) = site.permits.try_acquire_owned() else {
        return fail("busy");
    };
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Store::connect()?.device(&token, input)
    })
    .await;
    let value = match result {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => e.response(),
        Err(_) => return fail("internal_error"),
    };
    if value.get("error").is_some() {
        (StatusCode::BAD_REQUEST, Json(value)).into_response()
    } else {
        Json(json!({"result":value})).into_response()
    }
}

async fn api(State(site): State<Site>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<Request>(&body) else {
        return fail("invalid_input");
    };
    if serde_json::from_slice::<Value>(&body).ok() != Some(json!(request)) {
        return fail("invalid_input");
    }
    let cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(';')
                .find_map(|pair| pair.trim().strip_prefix("__Host-clade="))
        })
        .unwrap_or("")
        .to_owned();
    let Ok(permit) = site.permits.try_acquire_owned() else {
        return fail("busy");
    };
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Store::connect()?.browser(&site.origin, &cookie, request)
    })
    .await;
    let reply = match result {
        Ok(Ok(value)) => value,
        Ok(Err(err)) => return (StatusCode::BAD_REQUEST, Json(err.response())).into_response(),
        Err(_) => return fail("internal_error"),
    };
    let code = if reply.body.get("error").is_some() {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    let mut response = (code, Json(reply.body)).into_response();
    if let Some(token) = reply.cookie {
        let ttl = if token.is_empty() { 0 } else { 1800 };
        let Ok(value) = HeaderValue::from_str(&format!(
            "__Host-clade={token}; Secure; HttpOnly; Path=/; SameSite=Strict; Max-Age={ttl}"
        )) else {
            return fail("internal_error");
        };
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

pub fn serve() -> Result<Value, Error> {
    let port = std::env::var("CLADE_WEB_PORT")
        .unwrap_or_else(|_| "7310".into())
        .parse::<u16>()
        .map_err(|_| Error::Configuration)?;
    let mut store = Store::connect()?;
    store.check_browser()?;
    drop(store);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .map_err(|_| Error::Configuration)?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|_| Error::Configuration)?;
        let host = format!(
            "localhost:{}",
            listener
                .local_addr()
                .map_err(|_| Error::Configuration)?
                .port()
        );
        let site = Site {
            origin: format!("http://{host}"),
            host,
            permits: Arc::new(Semaphore::new(8)),
        };
        let app = Router::new()
            .route(
                "/",
                get(async || axum::response::Html(include_str!("index.html"))),
            )
            .route(
                "/app.js",
                get(async || {
                    (
                        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                        include_str!("app.js"),
                    )
                }),
            )
            .route(
                "/style.css",
                get(async || {
                    (
                        [(header::CONTENT_TYPE, "text/css")],
                        include_str!("style.css"),
                    )
                }),
            )
            .route(
                "/icons.svg",
                get(async || {
                    (
                        [(header::CONTENT_TYPE, "image/svg+xml")],
                        include_str!("icons.svg"),
                    )
                }),
            )
            .route("/api", post(api))
            .route("/device", post(device))
            .layer(DefaultBodyLimit::max(131072))
            .layer(middleware::from_fn_with_state(site.clone(), guard))
            .with_state(site.clone());
        eprintln!("Clade {}", site.origin);
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await
            .map_err(|_| Error::Configuration)?;
        Ok(json!({"stopped":true}))
    })
}
