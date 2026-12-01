// SPDX-License-Identifier: AGPL-3.0-or-later
//! The embedding **supplier**: an [`Embedder`](ros_madair_format::term_vectors::Embedder)
//! that runs a sentence-embedding model from a local ONNX file.
//!
//! Everything heavy is behind the `onnx` feature (ONNX Runtime and the Hugging
//! Face tokenizer). Without it this crate is the model-directory description
//! only ([`ModelConfig`]), so a default build of the workspace gains nothing.
//!
//! # The model directory
//!
//! The model is EXPLICIT configuration: a directory the caller names, holding
//!
//! | file | |
//! |---|---|
//! | `model.onnx` | the exported model (inputs `input_ids`, `attention_mask` and, if it takes them, `token_type_ids`; first output the token embeddings `[batch, tokens, dim]`) |
//! | `tokenizer.json` | the Hugging Face tokenizer |
//! | `rm-embed.json` | [`ModelConfig`]: the model id, pooling and query instruction |
//!
//! Nothing is ever downloaded by this crate. For development the two model
//! files come from the model's Hugging Face repository (for
//! `BAAI/bge-small-en-v1.5`: `onnx/model.onnx` and `tokenizer.json`).

use serde::{Deserialize, Serialize};

/// The file in a model directory that says what the model is.
pub const CONFIG_FILE: &str = "rm-embed.json";
pub const MODEL_FILE: &str = "model.onnx";
pub const TOKENIZER_FILE: &str = "tokenizer.json";

/// How token embeddings become one vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pooling {
    /// The first token's embedding (BGE, most BERT sentence models).
    Cls,
    /// The attention-masked mean of the token embeddings.
    Mean,
}

/// `rm-embed.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    /// The model id written into a head's vector file and compared by readers,
    /// e.g. `BAAI/bge-small-en-v1.5`.
    pub model: String,
    pub pooling: Pooling,
    /// What a query against the `label` channel is prefixed with (usually nothing).
    #[serde(default)]
    pub query_prefix_label: String,
    /// What a query against the `note` channel is prefixed with: the model's
    /// retrieval instruction, if it has one.
    #[serde(default)]
    pub query_prefix_note: String,
    /// Longest input in tokens; longer text is truncated. Default 512.
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
}

fn default_max_tokens() -> usize {
    512
}

#[cfg(feature = "onnx")]
mod onnx;
#[cfg(feature = "onnx")]
pub use onnx::OnnxEmbedder;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_parses_and_refuses_unknown_keys() {
        let c: ModelConfig = serde_json::from_str(
            r#"{"model": "BAAI/bge-small-en-v1.5", "pooling": "cls",
                "query_prefix_note": "Represent this sentence for searching relevant passages: "}"#,
        )
        .unwrap();
        assert_eq!(c.pooling, Pooling::Cls);
        assert_eq!(c.max_tokens, 512);
        assert_eq!(c.query_prefix_label, "");
        assert!(serde_json::from_str::<ModelConfig>(
            r#"{"model": "m", "pooling": "cls", "download": true}"#
        )
        .is_err());
    }
}
