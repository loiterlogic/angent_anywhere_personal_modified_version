//! Round-trips the local MeshCall Router: the Rust server side registers a
//! service and a Rust client calls it through the Go Router.

use aa_connector::mesh::{
    BoxFuture, Hub, MeshClient, RpcError, ServiceDef, ServiceHost, DSH_SYNC_SERVICE,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Notify;

fn router_available() -> bool {
    aa_connector::mesh::find_router_binary().is_some()
}

#[tokio::test]
async fn unary_and_streams_round_trip_through_router() {
    if !router_available() {
        eprintln!("meshcall-router not installed; skipping");
        return;
    }
    let hub = Arc::new(Hub::new());
    hub.ensure_started().await.expect("router starts");
    let service = ServiceDef::new("aa.dsh.v2.Sync")
        .unary(
            "ping",
            |payload: Value, _meta: Value| -> BoxFuture<Result<Value, RpcError>> {
                Box::pin(async move { Ok(json!({"pong": payload})) })
            },
        )
        .unary(
            "fail",
            |_payload: Value, _meta: Value| -> BoxFuture<Result<Value, RpcError>> {
                Box::pin(async move { Err(RpcError::new("subscription_unknown", "gone")) })
            },
        )
        .client_stream(
            "collect",
            |payload: Value,
             _meta: Value,
             mut rx: tokio::sync::mpsc::Receiver<Value>|
             -> BoxFuture<Result<Value, RpcError>> {
                Box::pin(async move {
                    let mut items = Vec::new();
                    while let Some(item) = rx.recv().await {
                        items.push(item);
                    }
                    Ok(json!({"request": payload, "items": items}))
                })
            },
        )
        .server_stream(
            "emit",
            |_payload: Value,
             _meta: Value,
             tx: tokio::sync::mpsc::Sender<Value>|
             -> BoxFuture<Result<(), RpcError>> {
                Box::pin(async move {
                    for index in 0..3 {
                        let _ = tx.send(json!({"index": index})).await;
                    }
                    Ok(())
                })
            },
        );
    let shutdown = Arc::new(Notify::new());
    let host = {
        let hub = hub.clone();
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            let result = ServiceHost::serve(
                hub,
                aa_connector::mesh::CONNECTOR_ROLE,
                "connector-test",
                vec![service],
                shutdown,
            )
            .await;
            assert!(result.is_ok(), "service host failed: {result:?}");
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let socket = hub.socket().to_path_buf();
    let client = MeshClient::connect(
        &socket,
        &hub.key(aa_connector::mesh::DSH_BRIDGE_ROLE),
        "client-test",
    )
    .await
    .expect("client connects");
    let result = client
        .call_unary(
            "aa.dsh.v2.Sync",
            "ping",
            json!({"hello": "world"}),
            None,
            std::time::Duration::from_secs(5),
        )
        .await
        .expect("ping succeeds");
    assert_eq!(result["pong"]["hello"], json!("world"));

    let error = client
        .call_unary(
            "aa.dsh.v2.Sync",
            "fail",
            json!({}),
            None,
            std::time::Duration::from_secs(5),
        )
        .await
        .expect_err("fail returns error");
    assert_eq!(error.code, "subscription_unknown");

    let result = client
        .call_client_stream(
            "aa.dsh.v2.Sync",
            "collect",
            json!({"request": true}),
            None,
            vec![json!({"a": 1}), json!({"a": 2})],
            std::time::Duration::from_secs(5),
        )
        .await
        .expect("client stream succeeds");
    assert_eq!(result["items"].as_array().unwrap().len(), 2);

    let (mut items, mut done) = client
        .call_server_stream("aa.dsh.v2.Sync", "emit", json!({}), None)
        .await
        .expect("server stream opens");
    // Client must grant output credit before the server emits items.
    let mut received = Vec::new();
    while let Some(item) = items.recv().await {
        received.push(item);
    }
    let done_result = done.recv().await.expect("stream end");
    assert_eq!(received.len(), 3, "stream result: {done_result:?}");
    assert!(done_result.is_ok(), "stream result: {done_result:?}");

    let _ = DSH_SYNC_SERVICE;
    shutdown.notify_waiters();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), host).await;
    client.close().await;
    hub.stop().await;
}

/// Regression: a Router closes peers idle for 45s. The client and service host
/// must ping often enough that a quiet server stream keeps its connection.
#[tokio::test]
async fn quiet_server_stream_survives_router_idle_timeout() {
    if !router_available() {
        eprintln!("meshcall-router not installed; skipping");
        return;
    }
    let hub = Arc::new(Hub::new());
    hub.ensure_started().await.expect("router starts");
    let service = ServiceDef::new("aa.dsh.v2.Sync").server_stream(
        "slow",
        |_payload: Value,
         _meta: Value,
         tx: tokio::sync::mpsc::Sender<Value>|
         -> BoxFuture<Result<(), RpcError>> {
            Box::pin(async move {
                tokio::time::sleep(std::time::Duration::from_secs(50)).await;
                let _ = tx.send(json!({"done": true})).await;
                Ok(())
            })
        },
    );
    let shutdown = Arc::new(Notify::new());
    let host = {
        let hub = hub.clone();
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            let _ = ServiceHost::serve(
                hub,
                aa_connector::mesh::CONNECTOR_ROLE,
                "connector-slow",
                vec![service],
                shutdown,
            )
            .await;
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let socket = hub.socket().to_path_buf();
    let client = MeshClient::connect(
        &socket,
        &hub.key(aa_connector::mesh::DSH_BRIDGE_ROLE),
        "client-slow",
    )
    .await
    .expect("client connects");
    let (mut items, mut done) = client
        .call_server_stream("aa.dsh.v2.Sync", "slow", json!({}), None)
        .await
        .expect("server stream opens");
    // Keep the call quiet past the Router's 45s connection idle timeout.
    let item = tokio::time::timeout(std::time::Duration::from_secs(55), items.recv())
        .await
        .expect("stream stayed open past the Router idle timeout")
        .expect("server item after idle period");
    assert_eq!(item["done"], json!(true));
    let result = done.recv().await.expect("stream end");
    assert!(result.is_ok(), "stream result: {result:?}");
    shutdown.notify_waiters();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), host).await;
    client.close().await;
    hub.stop().await;
}
