//! Answers that reach a sender who is still sending.
//!
//! A connection that is closed while data of the request is still unread is reset, and a sender who
//! is still sending gets the reset instead of the answer. That happens when a form with a file that
//! is too large is refused. So the server reads and drops what is left first, within limits, as
//! nginx does by default ("lingering close").

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, BodyDataStream, Bytes};
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use futures_util::{Stream, StreamExt};
use parking_lot::Mutex;

/// How much of a request is still read after it has been answered.
const LINGER_BYTES: usize = 32 * 1024 * 1024;
/// How long that may take.
const LINGER_TIME: Duration = Duration::from_secs(30);

/// Reads what is left of a request once it has been answered, before the answer is sent.
pub async fn linger(request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let unread = Arc::new(Mutex::new(body.into_data_stream()));
    let body = Body::from_stream(Unread(unread.clone()));
    let response = next.run(Request::from_parts(parts, body)).await;
    let rest = std::mem::replace(&mut *unread.lock(), Body::empty().into_data_stream());
    drain(rest, LINGER_BYTES, LINGER_TIME).await;
    response
}

/// The request as the handler sees it. What it leaves stays here.
struct Unread(Arc<Mutex<BodyDataStream>>);

impl Stream for Unread {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.lock().poll_next_unpin(context)
    }
}

/// Reads to the end, unless there is more than `bytes` or it takes longer than `time`.
async fn drain(mut rest: BodyDataStream, bytes: usize, time: Duration) {
    let reading = async {
        let mut read = 0;
        while let Some(Ok(data)) = rest.next().await {
            read += data.len();
            if read > bytes {
                break;
            }
        }
    };
    tokio::time::timeout(time, reading).await.ok();
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::routing::post;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use super::*;

    #[tokio::test]
    async fn a_sender_that_sends_everything_before_reading_gets_the_answer() {
        let refusing = post(async || "refused").layer(axum::middleware::from_fn(linger));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, Router::new().route("/", refusing)).into_future());
        // More than fits into the buffers of both ends, so the sender is still sending.
        let body = vec![b'x'; 24 * 1024 * 1024];
        let head = format!(
            "POST / HTTP/1.1\r\nHost: test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let mut connection = TcpStream::connect(address).await.unwrap();
        connection.write_all(head.as_bytes()).await.unwrap();
        connection.write_all(&body).await.unwrap();
        let mut answer = String::new();
        connection.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.ends_with("refused"), "{answer}");
    }

    /// Fails the test unless `drain` has stopped by itself.
    async fn stops(drain: impl Future<Output = ()>) {
        let stopped = tokio::time::timeout(Duration::from_secs(10), drain).await;
        assert!(stopped.is_ok(), "still reading");
    }

    #[tokio::test]
    async fn a_request_that_does_not_go_on_is_left_after_a_while() {
        let silent =
            Body::from_stream(futures_util::stream::pending::<Result<Bytes, axum::Error>>());
        stops(drain(silent.into_data_stream(), 1024, Duration::from_millis(50))).await;
    }

    #[tokio::test]
    async fn a_request_that_does_not_end_is_left_after_enough_of_it() {
        let data = Bytes::from_static(&[b'x'; 1024]);
        let endless = futures_util::stream::repeat_with(move || Ok::<_, axum::Error>(data.clone()));
        let endless = Body::from_stream(endless);
        stops(drain(endless.into_data_stream(), 64 * 1024, Duration::from_secs(60))).await;
    }
}
