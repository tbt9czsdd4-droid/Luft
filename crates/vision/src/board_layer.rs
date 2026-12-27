//! The part of the network that looks at the whole board (`LVIS` version 2).
//!
//! All pieces of a board come from the same set, so a doubtful square becomes clear next to the
//! others: a rook as dark as the black pawns is black, and the one "pawn" unlike all others is a
//! bishop. Every square compares itself with the other 63 (self-attention) and corrects its answer.

use crate::VisionError;
use crate::cnn::{
    ByteCursor, NUM_PIECE_CLASSES, SquareLogits, run_pwconv1x1_hwc, transpose_pwconv1x1,
};

const SQUARES: usize = 64;
const MAX_LOOKS: usize = 8;
const MAX_INNER: usize = 1024;
/// As in PyTorch's `LayerNorm`.
const NORM_EPS: f32 = 1e-5;

#[derive(Debug, Clone)]
pub(crate) struct BoardLayer {
    features: usize,
    looks: Vec<Look>,
    norm: Norm,
    correction: Dense,
}

/// One round of comparing: what the similar squares say, then a small network for each square.
#[derive(Debug, Clone)]
struct Look {
    heads: usize,
    inner: usize,
    norm: Norm,
    /// Question, key, and value of a square, one after the other.
    question: Dense,
    answer: Dense,
    think_norm: Norm,
    think_up: Dense,
    think_down: Dense,
}

#[derive(Debug, Clone)]
struct Norm {
    scale: Vec<f32>,
    shift: Vec<f32>,
}

#[derive(Debug, Clone)]
struct Dense {
    inputs: usize,
    outputs: usize,
    weights_t: Vec<f32>,
    biases: Vec<f32>,
}

impl BoardLayer {
    /// Reads the layer for squares that are described by `features` numbers.
    pub(crate) fn read(cursor: &mut ByteCursor<'_>, features: usize) -> Result<Self, VisionError> {
        let count = cursor.read_u32()? as usize;
        let inner = cursor.read_u32()? as usize;
        let heads = cursor.read_u32()? as usize;
        if count > MAX_LOOKS || inner == 0 || inner > MAX_INNER {
            return Err(VisionError::InvalidModel(format!(
                "invalid board layer ({count} looks with {inner} values)"
            )));
        }
        if heads == 0 || !inner.is_multiple_of(heads) {
            return Err(VisionError::InvalidModel(format!(
                "board layer: {inner} values cannot be split into {heads} heads"
            )));
        }
        let looks = (0..count)
            .map(|_| {
                Ok(Look {
                    heads,
                    inner,
                    norm: Norm::read(cursor, features)?,
                    question: Dense::read(cursor, features, 3 * inner)?,
                    answer: Dense::read(cursor, inner, features)?,
                    think_norm: Norm::read(cursor, features)?,
                    think_up: Dense::read(cursor, features, features)?,
                    think_down: Dense::read(cursor, features, features)?,
                })
            })
            .collect::<Result<_, VisionError>>()?;
        Ok(Self {
            features,
            looks,
            norm: Norm::read(cursor, features)?,
            correction: Dense::read(cursor, features, NUM_PIECE_CLASSES)?,
        })
    }

    /// Corrects `logits` with the `features` of all 64 squares, one square after the other.
    pub(crate) fn correct(&self, mut features: Vec<f32>, logits: &mut [SquareLogits; SQUARES]) {
        debug_assert_eq!(features.len(), SQUARES * self.features);
        for look in &self.looks {
            look.run(&mut features);
        }
        self.norm.run(&mut features);
        let corrections = self.correction.run(&features);
        for (square, correction) in logits
            .iter_mut()
            .zip(corrections.as_chunks::<NUM_PIECE_CLASSES>().0)
        {
            for (value, change) in square.iter_mut().zip(correction) {
                *value += change;
            }
        }
    }
}

impl Look {
    fn run(&self, features: &mut [f32]) {
        let mut normed = features.to_vec();
        self.norm.run(&mut normed);
        add(features, &self.answer.run(&self.compare(&normed)));

        let mut normed = features.to_vec();
        self.think_norm.run(&mut normed);
        let mut thought = self.think_up.run(&normed);
        for value in &mut thought {
            *value = value.max(0.0);
        }
        add(features, &self.think_down.run(&thought));
    }

    /// For every square the values of the others, weighted by how well they fit its question.
    fn compare(&self, normed: &[f32]) -> Vec<f32> {
        let asked = self.question.run(normed);
        let size = self.inner / self.heads;
        let scale = 1.0 / (size as f32).sqrt();
        let part = |square: usize, kind: usize, head: usize| {
            let start = square * 3 * self.inner + kind * self.inner + head * size;
            &asked[start..start + size]
        };
        let mut result = vec![0.0_f32; SQUARES * self.inner];
        for head in 0..self.heads {
            for square in 0..SQUARES {
                let question = part(square, 0, head);
                let mut weights: [f32; SQUARES] = std::array::from_fn(|other| {
                    let key = part(other, 1, head);
                    scale * question.iter().zip(key).map(|(q, k)| q * k).sum::<f32>()
                });
                softmax(&mut weights);
                let start = square * self.inner + head * size;
                let out = &mut result[start..start + size];
                for (other, weight) in weights.iter().enumerate() {
                    for (sum, value) in out.iter_mut().zip(part(other, 2, head)) {
                        *sum += weight * value;
                    }
                }
            }
        }
        result
    }
}

impl Norm {
    fn read(cursor: &mut ByteCursor<'_>, size: usize) -> Result<Self, VisionError> {
        Ok(Self {
            scale: cursor.read_f32_vec(size)?,
            shift: cursor.read_f32_vec(size)?,
        })
    }

    fn run(&self, values: &mut [f32]) {
        let size = self.scale.len();
        for square in values.chunks_exact_mut(size) {
            let mean = square.iter().sum::<f32>() / size as f32;
            let variance = square.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / size as f32;
            let factor = 1.0 / (variance + NORM_EPS).sqrt();
            for ((value, scale), shift) in square.iter_mut().zip(&self.scale).zip(&self.shift) {
                *value = (*value - mean) * factor * scale + shift;
            }
        }
    }
}

impl Dense {
    fn read(
        cursor: &mut ByteCursor<'_>,
        inputs: usize,
        outputs: usize,
    ) -> Result<Self, VisionError> {
        let weights = cursor.read_f32_vec(inputs * outputs)?;
        Ok(Self {
            inputs,
            outputs,
            weights_t: transpose_pwconv1x1(&weights, outputs, inputs),
            biases: cursor.read_f32_vec(outputs)?,
        })
    }

    /// The same as a 1x1 convolution over 64 pixels.
    fn run(&self, input: &[f32]) -> Vec<f32> {
        let mut output = vec![0.0; SQUARES * self.outputs];
        run_pwconv1x1_hwc(
            input,
            SQUARES,
            self.inputs,
            &mut output,
            self.outputs,
            &self.weights_t,
            &self.biases,
        );
        output
    }
}

fn add(values: &mut [f32], changes: &[f32]) {
    for (value, change) in values.iter_mut().zip(changes) {
        *value += change;
    }
}

fn softmax(values: &mut [f32]) {
    let highest = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0;
    for value in values.iter_mut() {
        *value = (*value - highest).exp();
        sum += *value;
    }
    for value in values {
        *value /= sum;
    }
}
