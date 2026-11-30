use crate::db::Result;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::{ALLOW, CACHE_CONTROL, CONTENT_TYPE, HOST, ORIGIN},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    convert::Infallible,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};

struct Endpoint {
    database: PathBuf,
    host: String,
    origin: String,
    path: String,
}

pub fn listen(database: &Path) -> Result<String> {
    let listener =
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| error.to_string())?;
    let host = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .to_string();
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let listener = {
        let _runtime = runtime.enter();
        tokio::net::TcpListener::from_std(listener).map_err(|error| error.to_string())?
    };
    let endpoint = Arc::new(Endpoint {
        database: database.to_owned(),
        origin: format!("http://{host}"),
        host,
        path: format!("/mcp/{}", uuid::Uuid::new_v4()),
    });
    let url = format!("{}{}", endpoint.origin, endpoint.path);

    // The listener is scoped to the project's crawler process.
    std::thread::Builder::new()
        .name("spidey-mcp".into())
        .spawn(move || runtime.block_on(serve(listener, endpoint)))
        .map_err(|error| error.to_string())?;
    Ok(url)
}

async fn serve(listener: tokio::net::TcpListener, endpoint: Arc<Endpoint>) {
    let slots = Arc::new(Semaphore::new(8));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let endpoint = endpoint.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let handle = service_fn(|request| async {
                Ok::<_, Infallible>(handle(request, endpoint.clone()).await)
            });
            let connection = http1::Builder::new()
                .keep_alive(false)
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(3))
                .max_buf_size(16_384)
                .serve_connection(TokioIo::new(stream), handle);
            let _ = timeout(Duration::from_secs(10), connection).await;
        });
    }
}

async fn handle(request: Request<Incoming>, endpoint: Arc<Endpoint>) -> Response<Full<Bytes>> {
    let headers = request.headers();
    let mut origins = headers.get_all(ORIGIN).iter();
    if headers
        .get(HOST)
        .is_none_or(|value| value != endpoint.host.as_str())
        || origins
            .next()
            .is_some_and(|value| value != endpoint.origin.as_str())
        || origins.next().is_some()
    {
        return reply(StatusCode::FORBIDDEN, None);
    }
    if request.uri().path_and_query().map(|value| value.as_str()) != Some(&endpoint.path) {
        return reply(StatusCode::NOT_FOUND, None);
    }
    if request.method() != Method::POST {
        let mut response = reply(StatusCode::METHOD_NOT_ALLOWED, None);
        response
            .headers_mut()
            .insert(ALLOW, "POST".parse().unwrap());
        return response;
    }
    if headers.get("mcp-protocol-version").is_some_and(|value| {
        value
            .to_str()
            .map_or(true, |version| !super::supports_version(version))
    }) {
        return reply(StatusCode::BAD_REQUEST, None);
    }
    if !headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
    {
        return reply(StatusCode::UNSUPPORTED_MEDIA_TYPE, None);
    }

    let body = Limited::new(request.into_body(), super::MAX_BYTES);
    let data = match timeout(Duration::from_secs(3), body.collect()).await {
        Ok(Ok(body)) => body.to_bytes(),
        Ok(Err(error)) if error.is::<LengthLimitError>() => {
            return reply(StatusCode::PAYLOAD_TOO_LARGE, None);
        }
        Ok(Err(_)) => return reply(StatusCode::BAD_REQUEST, None),
        Err(_) => return reply(StatusCode::REQUEST_TIMEOUT, None),
    };
    let message = match serde_json::from_slice(&data) {
        Ok(message) => message,
        Err(_) => {
            let error = super::error(serde_json::Value::Null, -32700, "Invalid JSON");
            return reply(StatusCode::BAD_REQUEST, Some(super::encode(error)));
        }
    };
    // HTTP is stateless. Each request is authorized by the endpoint's URL.
    match tokio::task::spawn_blocking(move || {
        super::respond(&endpoint.database, message, &mut true, true).map(super::encode)
    })
    .await
    {
        Ok(Some(data)) => reply(StatusCode::OK, Some(data)),
        Ok(None) => reply(StatusCode::ACCEPTED, None),
        Err(_) => reply(StatusCode::INTERNAL_SERVER_ERROR, None),
    }
}

fn reply(status: StatusCode, data: Option<Vec<u8>>) -> Response<Full<Bytes>> {
    let mut response = Response::builder()
        .status(status)
        .header(CACHE_CONTROL, "no-store");
    if data.is_some() {
        response = response.header(CONTENT_TYPE, "application/json");
    }
    response
        .body(Full::new(Bytes::from(data.unwrap_or_default())))
        .unwrap()
}
