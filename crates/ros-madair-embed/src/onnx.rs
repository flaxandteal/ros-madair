// SPDX-License-Identifier: AGPL-3.0-or-later
//! ONNX Runtime + tokenizer behind [`Embedder`].

use std::path::Path;
use std::sync::Mutex;

use ort::session::Session;
use ort::value::Tensor;
use ros_madair_format::term_vectors::{Embedder, TermVectorSpace};
use sha2::{Digest, Sha256};
use tokenizers::{PaddingParams, PaddingStrategy, Tokenizer, TruncationParams};

use crate::{ModelConfig, Pooling, CONFIG_FILE, MODEL_FILE, TOKENIZER_FILE};

/// Texts per model call. Small batches keep the padded width near each text's
/// own length (labels are a few tokens, scope notes a few dozen).
const BATCH: usize = 32;

pub struct OnnxEmbedder {
    space: TermVectorSpace,
    pooling: Pooling,
    tokenizer: Tokenizer,
    session: Mutex<Session>,
    takes_token_types: bool,
    floors: Option<(f32, f32)>,
}

impl OnnxEmbedder {
    /// Open the model in `dir` (see the crate docs for its three files).
    /// `threads` = intra-op threads; 0 leaves it to the runtime.
    pub fn open(dir: &Path, threads: usize) -> Result<Self, String> {
        let config_path = dir.join(CONFIG_FILE);
        let config: ModelConfig = serde_json::from_slice(
            &std::fs::read(&config_path)
                .map_err(|e| format!("reading {}: {e}", config_path.display()))?,
        )
        .map_err(|e| format!("{}: {e}", config_path.display()))?;
        let model_path = dir.join(MODEL_FILE);
        let bytes = std::fs::read(&model_path)
            .map_err(|e| format!("reading {}: {e}", model_path.display()))?;
        let sha = ros_madair_format::hex(&Sha256::digest(&bytes));
        let mut builder = Session::builder().map_err(|e| format!("onnxruntime: {e}"))?;
        if threads > 0 {
            builder = builder
                .with_intra_threads(threads)
                .map_err(|e| format!("onnxruntime: {e}"))?;
        }
        let session = builder
            .commit_from_memory(&bytes)
            .map_err(|e| format!("loading {}: {e}", model_path.display()))?;
        drop(bytes);
        let takes_token_types = session
            .inputs()
            .iter()
            .any(|i| i.name() == "token_type_ids");
        let tokenizer_path = dir.join(TOKENIZER_FILE);
        let mut tokenizer = Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| format!("{}: {e}", tokenizer_path.display()))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: config.max_tokens,
                ..Default::default()
            }))
            .map_err(|e| format!("tokenizer: {e}"))?;
        tokenizer.with_padding(Some(PaddingParams {
            strategy: PaddingStrategy::BatchLongest,
            ..Default::default()
        }));
        let mut me = OnnxEmbedder {
            space: TermVectorSpace::new(config.model.clone(), 1),
            pooling: config.pooling,
            tokenizer,
            session: Mutex::new(session),
            takes_token_types,
            floors: match (config.floor_label, config.floor_note) {
                (Some(l), Some(n)) => Some((l, n)),
                (None, None) => None,
                _ => {
                    return Err(format!(
                        "{}: give both floor_label and floor_note, or neither",
                        config_path.display()
                    ))
                }
            },
        };
        // The vector length is whatever the model gives.
        let probe = me.run(&["dimension probe"])?;
        me.space.dim = probe.first().map(Vec::len).unwrap_or(0);
        if me.space.dim == 0 {
            return Err(format!(
                "{}: the model returned no vector",
                model_path.display()
            ));
        }
        me.space.query_prefix_label = config.query_prefix_label;
        me.space.query_prefix_note = config.query_prefix_note;
        me.space.model_sha256 = Some(sha);
        Ok(me)
    }

    /// Embed in batches of similar length (a batch is padded to its longest
    /// text, so mixing a label with a paragraph wastes most of the work), and
    /// hand the vectors back in the order asked.
    fn run(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        let mut order: Vec<usize> = (0..texts.len()).collect();
        order.sort_by_key(|i| texts[*i].len());
        let sorted: Vec<&str> = order.iter().map(|i| texts[*i]).collect();
        let vectors = self.run_in_order(&sorted)?;
        let mut out: Vec<Vec<f32>> = vec![Vec::new(); texts.len()];
        for (i, v) in order.into_iter().zip(vectors) {
            out[i] = v;
        }
        Ok(out)
    }

    fn run_in_order(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        let mut out = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(BATCH) {
            let encodings = self
                .tokenizer
                .encode_batch(chunk.to_vec(), true)
                .map_err(|e| format!("tokenizer: {e}"))?;
            let rows = encodings.len();
            let width = encodings.first().map(|e| e.get_ids().len()).unwrap_or(0);
            let mut ids: Vec<i64> = Vec::with_capacity(rows * width);
            let mut mask: Vec<i64> = Vec::with_capacity(rows * width);
            let mut types: Vec<i64> = Vec::with_capacity(rows * width);
            for e in &encodings {
                ids.extend(e.get_ids().iter().map(|x| *x as i64));
                mask.extend(e.get_attention_mask().iter().map(|x| *x as i64));
                types.extend(e.get_type_ids().iter().map(|x| *x as i64));
            }
            let shape = [rows, width];
            let err = |e: ort::Error| format!("onnxruntime: {e}");
            let ids_t = Tensor::from_array((shape, ids)).map_err(err)?;
            let mask_t = Tensor::from_array((shape, mask.clone())).map_err(err)?;
            let mut session = self
                .session
                .lock()
                .map_err(|_| "onnxruntime: session poisoned".to_string())?;
            let outputs = if self.takes_token_types {
                let types_t = Tensor::from_array((shape, types)).map_err(err)?;
                session.run(ort::inputs!["input_ids" => ids_t, "attention_mask" => mask_t, "token_type_ids" => types_t])
            } else {
                session.run(ort::inputs!["input_ids" => ids_t, "attention_mask" => mask_t])
            }
            .map_err(err)?;
            let (dims, data) = outputs[0].try_extract_tensor::<f32>().map_err(err)?;
            if dims.len() != 3 || dims[0] as usize != rows || dims[1] as usize != width {
                return Err(format!(
                    "onnxruntime: the model's first output has shape {dims:?}; expected [batch, tokens, dim] token embeddings"
                ));
            }
            let dim = dims[2] as usize;
            for r in 0..rows {
                let row = &data[r * width * dim..(r + 1) * width * dim];
                let mut v = vec![0f32; dim];
                match self.pooling {
                    Pooling::Cls => v.copy_from_slice(&row[..dim]),
                    Pooling::Mean => {
                        let mut n = 0f32;
                        for t in 0..width {
                            if mask[r * width + t] != 0 {
                                n += 1.0;
                                for (a, b) in v.iter_mut().zip(&row[t * dim..(t + 1) * dim]) {
                                    *a += b;
                                }
                            }
                        }
                        if n > 0.0 {
                            for a in &mut v {
                                *a /= n;
                            }
                        }
                    }
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    for a in &mut v {
                        *a /= norm;
                    }
                }
                out.push(v);
            }
        }
        Ok(out)
    }
}

impl Embedder for OnnxEmbedder {
    fn space(&self) -> &TermVectorSpace {
        &self.space
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        self.run(texts)
    }

    fn floors(&self) -> Option<(f32, f32)> {
        self.floors
    }

    /// Per word of `text`, the tokenizer's pieces as substrings of the text
    /// (from the offsets, so the answer does not depend on how a tokenizer
    /// marks a continuation: `##ex`, `▁per`).
    fn pieces(&self, text: &str) -> Option<Vec<Vec<String>>> {
        let encoding = self.tokenizer.encode(text, false).ok()?;
        let mut words: Vec<Vec<String>> = Vec::new();
        let mut last: Option<u32> = None;
        for (word, (from, to)) in encoding.get_word_ids().iter().zip(encoding.get_offsets()) {
            let Some(word) = word else { continue };
            let piece = text.get(*from..*to)?.trim();
            if piece.is_empty() {
                continue;
            }
            if last != Some(*word) {
                words.push(Vec::new());
                last = Some(*word);
            }
            words.last_mut()?.push(piece.to_string());
        }
        Some(words)
    }
}
