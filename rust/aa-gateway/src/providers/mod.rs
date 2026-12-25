//! Provider adapters for the four channel backends.
//!
//! Every provider implements the same [`Provider`] contract: model discovery,
//! credential expiry/refresh, display naming, non-streaming chat and a pure
//! stream of [`crate::model::StreamEvent`]. Channel-specific wire quirks stay
//! here; protocol encoding lives in `crate::protocol`.

pub mod common;
pub mod http;
pub mod raccoon;
pub mod raccoon_login;
pub mod trae;
pub mod trae_agent_v3;
pub mod workbuddy;
pub mod workbuddy_login;

use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use serde_json::Value;

use crate::config::CatalogModel;
use crate::error::GatewayResult;
use crate::model::{ChatRequest, ChatResponse, StreamEvent};

pub trait Provider: Send + Sync {
    fn channel(&self) -> &'static str;

    fn refreshable(&self, credential: &Value) -> bool;

    fn expired(&self, credential: &Value) -> bool;

    fn display_name(&self, credential: &Value, fallback: &str) -> String;

    /// Refresh the provider-native credential blob. `credential` is the
    /// current blob; the returned blob replaces it atomically in the store.
    fn refresh<'a>(
        &'a self,
        client: &'a reqwest::Client,
        credential: &'a Value,
    ) -> BoxFuture<'a, GatewayResult<Value>>;

    fn chat<'a>(
        &'a self,
        client: &'a reqwest::Client,
        model: &'a str,
        credential: &'a Value,
        request: &'a ChatRequest,
        options: Option<&'a crate::providers::ChannelOptions>,
    ) -> BoxFuture<'a, GatewayResult<ChatResponse>>;

    fn chat_stream<'a>(
        &'a self,
        client: &'a reqwest::Client,
        model: &'a str,
        credential: &'a Value,
        request: &'a ChatRequest,
        options: Option<&'a crate::providers::ChannelOptions>,
    ) -> BoxFuture<'a, GatewayResult<BoxStream<'static, GatewayResult<StreamEvent>>>>;

    fn list_models<'a>(
        &'a self,
        client: &'a reqwest::Client,
        credential: &'a Value,
    ) -> BoxFuture<'a, GatewayResult<Vec<CatalogModel>>>;
}

/// Per-request channel options resolved from the persisted model catalog
/// (for example the TRAE `function` channel a model belongs to).
#[derive(Debug, Clone, Default)]
pub struct ChannelOptions {
    pub function: Option<String>,
}

pub fn provider_for(channel: &str) -> Option<&'static dyn Provider> {
    match channel {
        "trae" => Some(&trae::TraeProvider),
        "raccoon" => Some(&raccoon::RaccoonProvider),
        "workbuddy" | "workbuddy-global" => Some(&workbuddy::WorkBuddyProvider),
        _ => None,
    }
}
