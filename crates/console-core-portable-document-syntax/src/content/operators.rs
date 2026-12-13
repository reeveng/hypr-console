#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "the PDF operator table defines the operand types and typed dispatch together"
  )
)]
macro_rules! pdf_operators {
  (
    $($spelling:tt => $name:ident $(<$($lifetime:lifetime),+>)?,
      $kind:ident $(($($index:literal : $field:ty),+))?;)*
  ) => {
    $(pdf_operators!(@define $kind, $spelling, $name $(<$($lifetime),+>)? $(( $($index: $field),+ ))?);)*

    #[derive(Debug, PartialEq, Clone)]
    pub enum TypedInstruction<'b, 'a> {
      $($name($name $(<$($lifetime),+>)?),)*
      Fallback(&'b Operator<'a>),
    }

    impl<'b, 'a> TypedInstruction<'b, 'a> {
      #[inline(always)]
      pub(crate) fn dispatch(
        instruction: &Instruction<'b, 'a>,
      ) -> Result<Option<Self>, console_core_never::Never> {
        Ok(match instruction.operator.as_ref() {
          $(<$name $(<$($lifetime),+>)? as OperatorTrait<'b, 'a>>::OPERATOR_BYTES => {
            $name::from_stack(instruction.operands).map(Self::$name)
          },)*
          _ => Some(Self::Fallback(instruction.operator)),
        })
      }
    }
  };
  (@define unit, $spelling:literal, $name:ident) => {
    #[derive(Debug, PartialEq, Clone)]
    pub struct $name;

    op0!($name, $spelling);
  };
  (@define all, $spelling:literal, $name:ident) => {
    pdf_operators!(@operands $name(Vec<Number>));
    op_all!($name, $spelling);
  };
  (
    @define fixed, $spelling:literal, $name:ident
    $(<$($lifetime:lifetime),+>)? ($($index:literal : $field:ty),+)
  ) => {
    pdf_operators!(@operands $name $(<$($lifetime),+>)? ($($field),+));
    op_fixed!($name $(<$($lifetime),+>)?, $spelling, $($index),+);
  };
  (@define manual, _, $name:ident <$($lifetime:lifetime),+>) => {};
  (@operands $name:ident $(<$($lifetime:lifetime),+>)? ($($field:ty),+)) => {
    #[derive(Debug, PartialEq, Clone)]
    #[cfg_attr(
      dylint_lib = "explicit065_checked_constructors",
      expect(
        explicit065_checked_constructors,
        reason = "Each field is an independent PDF operand and TryFrom only checks the instruction variant"
      )
    )]
    pub struct $name $(<$($lifetime),+>)? ($(pub $field),+);
  };
}

pdf_operators! {

  "BX" => BeginCompatibility, unit;
  "EX" => EndCompatibility, unit;


  "q" => SaveState, unit;
  "Q" => RestoreState, unit;
  "cm" => Transform, fixed(0: Number, 1: Number, 2: Number, 3: Number, 4: Number, 5: Number);
  "w" => LineWidth, fixed(0: Number);
  "J" => LineCap, fixed(0: Number);
  "j" => LineJoin, fixed(0: Number);
  "M" => MiterLimit, fixed(0: Number);
  "d" => DashPattern<'b, 'a>, fixed(0: &'b Array<'a>, 1: Number);
  "ri" => RenderingIntent<'b, 'a>, fixed(0: &'b Name<'a>);
  "i" => FlatnessTolerance, fixed(0: Number);
  "gs" => SetGraphicsState<'b, 'a>, fixed(0: &'b Name<'a>);


  "m" => MoveTo, fixed(0: Number, 1: Number);
  "l" => LineTo, fixed(0: Number, 1: Number);
  "c" => CubicTo, fixed(0: Number, 1: Number, 2: Number, 3: Number, 4: Number, 5: Number);
  "v" => CubicStartTo, fixed(0: Number, 1: Number, 2: Number, 3: Number);
  "y" => CubicEndTo, fixed(0: Number, 1: Number, 2: Number, 3: Number);
  "h" => ClosePath, unit;
  "re" => RectPath, fixed(0: Number, 1: Number, 2: Number, 3: Number);


  "S" => StrokePath, unit;
  "s" => CloseAndStrokePath, unit;
  "f" => FillPathNonZero, unit;
  "F" => FillPathNonZeroCompatibility, unit;
  "f*" => FillPathEvenOdd, unit;
  "B" => FillAndStrokeNonZero, unit;
  "B*" => FillAndStrokeEvenOdd, unit;
  "b" => CloseFillAndStrokeNonZero, unit;
  "b*" => CloseFillAndStrokeEvenOdd, unit;
  "n" => EndPath, unit;


  "W" => ClipNonZero, unit;
  "W*" => ClipEvenOdd, unit;


  "CS" => ColorSpaceStroke<'b, 'a>, fixed(0: &'b Name<'a>);
  "cs" => ColorSpaceNonStroke<'b, 'a>, fixed(0: &'b Name<'a>);
  "SC" => StrokeColor, all;
  _ => StrokeColorNamed<'b, 'a>, manual;
  "sc" => NonStrokeColor, all;
  _ => NonStrokeColorNamed<'b, 'a>, manual;
  "G" => StrokeColorDeviceGray, fixed(0: Number);
  "g" => NonStrokeColorDeviceGray, fixed(0: Number);
  "RG" => StrokeColorDeviceRgb, fixed(0: Number, 1: Number, 2: Number);
  "rg" => NonStrokeColorDeviceRgb, fixed(0: Number, 1: Number, 2: Number);
  "K" => StrokeColorCmyk, fixed(0: Number, 1: Number, 2: Number, 3: Number);
  "k" => NonStrokeColorCmyk, fixed(0: Number, 1: Number, 2: Number, 3: Number);


  "sh" => Shading<'b, 'a>, fixed(0: &'b Name<'a>);


  "Do" => XObject<'b, 'a>, fixed(0: &'b Name<'a>);


  "BI" => InlineImage<'b, 'a>, fixed(0: &'b Stream<'a>);


  "Tc" => CharacterSpacing, fixed(0: Number);
  "Tw" => WordSpacing, fixed(0: Number);
  "Tz" => HorizontalScaling, fixed(0: Number);
  "TL" => TextLeading, fixed(0: Number);
  "Tf" => TextFont<'b, 'a>, fixed(0: &'b Name<'a>, 1: Number);
  "Tr" => TextRenderingMode, fixed(0: Number);
  "Ts" => TextRise, fixed(0: Number);


  "BT" => BeginText, unit;
  "ET" => EndText, unit;


  "Td" => NextLine, fixed(0: Number, 1: Number);
  "TD" => NextLineAndSetLeading, fixed(0: Number, 1: Number);
  "Tm" => SetTextMatrix, fixed(0: Number, 1: Number, 2: Number, 3: Number, 4: Number, 5: Number);
  "T*" => NextLineUsingLeading, unit;


  "Tj" => ShowText<'b, 'a>, fixed(0: &'b object::String<'a>);
  "'" => NextLineAndShowText<'b, 'a>, fixed(0: &'b object::String<'a>);
  "\"" => ShowTextWithParameters<'b, 'a>, fixed(0: Number, 1: Number, 2: &'b object::String<'a>);
  "TJ" => ShowTexts<'b, 'a>, fixed(0: &'b Array<'a>);


  "d0" => ColorGlyph, fixed(0: Number, 1: Number);
  "d1" => ShapeGlyph, fixed(0: Number, 1: Number, 2: Number, 3: Number, 4: Number, 5: Number);


  "MP" => MarkedContentPoint<'b, 'a>, fixed(0: &'b Name<'a>);
  "DP" => MarkedContentPointWithProperties<'b, 'a>, fixed(0: &'b Name<'a>, 1: &'b Object<'a>);
  "BMC" => BeginMarkedContent<'b, 'a>, fixed(0: &'b Name<'a>);
  "BDC" => BeginMarkedContentWithProperties<'b, 'a>, fixed(0: &'b Name<'a>, 1: &'b Object<'a>);
  "EMC" => EndMarkedContent, unit;
}
