//! Quantization weights in the decoder's transform order.

use console_core_aomedia_video_1_quantization::{Matrices, MatrixSize, for_transforms};
use strum::EnumCount;

use crate::src::levels::TxfmSize;

pub static QUANTIZATION_MATRICES: Matrices<{ TxfmSize::COUNT }> = {
  use MatrixSize::*;

  let Ok(matrices) = for_transforms([
    FourByFour,
    EightByEight,
    SixteenBySixteen,
    ThirtyTwoByThirtyTwo,
    ThirtyTwoByThirtyTwo,
    EightByFour,
    FourByEight,
    SixteenByEight,
    EightBySixteen,
    ThirtyTwoBySixteen,
    SixteenByThirtyTwo,
    ThirtyTwoByThirtyTwo,
    ThirtyTwoByThirtyTwo,
    SixteenByFour,
    FourBySixteen,
    ThirtyTwoByEight,
    EightByThirtyTwo,
    ThirtyTwoBySixteen,
    SixteenByThirtyTwo,
  ]);
  matrices
};
