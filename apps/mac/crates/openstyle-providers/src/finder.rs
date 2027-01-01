//! The two small models of the search on this Mac, each in a process of its own (`mlx-embed`, `mlx-rerank`): one
//! makes a vector of a text, and the other says how well a text answers a question. They take their memory from
//! the same pool as the language models.

use crate::{
    data::{DATA, FindModel},
    http::{Error, Http},
    local::Programs,
    pool::{self, Shared},
};
use serde_json::{Value, json};
use std::time::Duration;

/// Texts in one request.
pub const BATCH: usize = 16;
/// The worker takes at most so many.
pub const MOST_ANSWERS: usize = 64;
const PAIRS: usize = 8;
const LIMIT: Duration = Duration::from_secs(120);

/// What EmbeddingGemma 2 wants before a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Document,
    Query,
}

impl Kind {
    fn before(self) -> &'static str {
        match self {
            Self::Document => "title: none | text: ",
            Self::Query => "task: search result | query: ",
        }
    }
}

pub struct Finder {
    http: Http,
    programs: Programs,
    pool: Shared,
}

/// The most that the worker needs for one full request: 2.1 GiB (embed) and 2.8 GiB (rerank) in a measure on
/// an M5 Max. What MLX keeps in its cache after that is not in it.
fn peak(model: &FindModel) -> u64 {
    model.card.size + 7 * (1 << 28)
}

/// The model of the setting `search_embedding_model`.
pub fn model(id: &str) -> Option<&'static FindModel> {
    DATA.embed_models.iter().find(|m| m.id == id)
}

impl Finder {
    pub fn new(http: Http, programs: Programs, pool: Shared) -> Self {
        Self {
            http,
            programs,
            pool,
        }
    }

    pub fn has(&self, model: &FindModel) -> bool {
        self.programs.mlx.is_some()
            && self
                .programs
                .has_version(&model.hf_id, Some(&model.revision))
    }

    pub fn can_rerank(&self) -> bool {
        self.has(&DATA.rerank_model)
    }

    /// A Mac with little memory gives it back soon.
    fn keep(&self) -> Option<Duration> {
        let small = self.programs.ram.unwrap_or_else(pool::ram) <= 8 << 30;
        Some(Duration::from_secs(if small { 30 } else { 300 }))
    }

    async fn ask(
        &self,
        mode: &str,
        model: &'static FindModel,
        path: &str,
        body: Value,
    ) -> Result<Value, Error> {
        if !self
            .programs
            .has_version(&model.hf_id, Some(&model.revision))
        {
            return Err(Error::Missing(model.id.clone()));
        }
        let spec = |port: u16| {
            let port = port.to_string();
            let (id, revision) = (&*model.hf_id, &*model.revision);
            self.programs
                .mlx_spec(&[mode, "--model", id, "--revision", revision, "--port", &port])
        };
        let work = async |running: &mut crate::local::Running| {
            let url = format!("http://127.0.0.1:{}/v1/{path}", running.port);
            let send = |client: &reqwest::Client| client.post(url).json(&body);
            self.http.once("The model of the search", LIMIT, send).await
        };
        let own = (&*model.id, peak(model));
        self.pool.help(own, self.keep(), spec, work).await
    }

    /// One vector for each text, in its order. A bad answer is an error, and never a part of the vectors.
    pub async fn embed(
        &self,
        model: &'static FindModel,
        kind: Kind,
        texts: &[String],
    ) -> Result<Vec<Vec<f32>>, Error> {
        let mut all = vec![];
        for texts in texts.chunks(BATCH) {
            let input: Vec<String> = texts
                .iter()
                .map(|t| format!("{}{t}", kind.before()))
                .collect();
            let body = json!({ "model": model.hf_id, "input": input });
            let answer = self.ask("--embed", model, "embeddings", body).await?;
            let mut rows = vec![None; texts.len()];
            for row in answer["data"].as_array().into_iter().flatten() {
                let place = row["index"].as_u64().and_then(|i| rows.get_mut(i as usize));
                let numbers = row["embedding"].as_array().into_iter().flatten();
                let vector: Option<Vec<f32>> =
                    numbers.map(|n| n.as_f64().map(|n| n as f32)).collect();
                if let (Some(place), Some(vector)) = (place, vector)
                    && vector.len() == model.dims
                    && vector.iter().all(|n| n.is_finite())
                {
                    *place = Some(vector);
                }
            }
            let rows: Option<Vec<_>> = rows.into_iter().collect();
            all.extend(rows.ok_or_else(|| {
                Error::Answer("The model of the search gave wrong vectors.".into())
            })?);
        }
        Ok(all)
    }

    /// From 0 to 1 for each text, in its order.
    pub async fn rerank(&self, question: &str, texts: &[String]) -> Result<Vec<f64>, Error> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        let body = json!({ "query": question, "documents": texts, "batch": PAIRS });
        let answer = self
            .ask("--rerank", &DATA.rerank_model, "rerank", body)
            .await?;
        let scores = answer["scores"].as_array().into_iter().flatten();
        let scores: Option<Vec<f64>> = scores.map(Value::as_f64).collect();
        let scores = scores.filter(|s| s.len() == texts.len());
        scores.ok_or_else(|| Error::Answer("The model of the search gave wrong scores.".into()))
    }

    /// Loads the model, so that a fault shows when the person chooses it, and not at the first search.
    pub async fn warm(&self, model: &'static FindModel) -> Result<(), Error> {
        self.embed(model, Kind::Query, &["hello".into()])
            .await
            .map(drop)
    }

    pub async fn stop_embed(&self) {
        for model in &DATA.embed_models {
            self.pool.stop_one(&model.id).await;
        }
    }
}
