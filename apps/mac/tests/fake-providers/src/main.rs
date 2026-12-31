//! A false provider server for the tests. It prints its address and answers on this Mac only.
//! It stops when its standard input closes, so it never outlives the test that started it.

use axum::{Router, routing::get};
use tokio::io::AsyncReadExt;

#[tokio::main]
async fn main() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("port");
    println!("http://{}", listener.local_addr().expect("address"));
    let app = Router::new().route("/health", get(|| async { "ok" }));
    let parent_gone = async {
        let mut rest = Vec::new();
        let _ = tokio::io::stdin().read_to_end(&mut rest).await;
    };
    tokio::select! {
        r = axum::serve(listener, app) => r.expect("server"),
        () = parent_gone => {}
    }
    // The blocking read of the standard input would hold the runtime.
    std::process::exit(0);
}
