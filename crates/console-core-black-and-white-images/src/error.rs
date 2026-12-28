
console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DecodeError {
    EndOfData => "unexpected end of input",
    ReservedBits => "reserved bits must be zero",
    MissingPageInformation => "missing page information segment",
    UnknownPageHeight => "page height unknown with no stripe segments",
    EmptyPage => "page has zero width or height",
    UnknownSegmentType => "unknown or reserved segment type",
    InvalidReferredCount => "invalid referred-to segment count",
    InvalidReference => "segment refers to larger segment number",
    MissingEndMarker => "missing end marker for unknown-length region",
    MissingPatternDictionary => "missing required pattern dictionary",
    InvalidHuffmanCode => "invalid Huffman code",
    InvalidTableSelection => "invalid Huffman table selection",
    MissingTables => "not enough referred Huffman tables",
    UnexpectedOutOfBand => "unexpected out-of-band value",
    ConflictingCodes => "conflicting Huffman codes",
    PrefixTooLong => "Huffman prefix length too large",
    InvalidCombinationOperator => "invalid combination operator",
    InvalidDimension => "invalid dimension value",
    InvalidMmrData => "invalid MMR-encoded data",
    GrayScaleOutOfRange => "gray-scale value exceeds pattern count",
    InvalidAdaptivePixel => "invalid adaptive template pixel location",
    NoSymbols => "no symbols available",
    TooManySymbols => "symbol dictionary contains too many symbols",
    SymbolOutOfRange => "symbol ID out of range",
    InvalidSymbol => "invalid symbol encountered",
    InvalidStripDelta => "strip delta overflow",
    TooManyInstances => "too many symbol instances",
    Overflow => "a size or a position overflowed",
  }
}

impl core::error::Error for DecodeError {}
