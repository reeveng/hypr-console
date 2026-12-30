//! Lowers the scalar subset accepted by `compute_kernel!`.
//! The statement form `match (condition).then_some(())` accepts a `Some(())`
//! block followed by a `None` block and evaluates the condition once.
//! Unsigned integer matches accept u32 literals and a final wildcard block.

use console_core_arithmetic::WithinLimitsAdd;
use std::cmp::Ordering;
use std::fmt::{self, Write};
use std::io;

use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};

const ACCESS: &str = r#"
layout(push_constant) uniform Dispatch { uint params[8]; };
layout(set = 0, binding = 0, std430) buffer Arena { uint words[]; } arena;

uint console_id(uint i) { return i < 3u ? gl_GlobalInvocationID[i] : 0u; }
uint console_param(uint i) { return i < 8u ? params[i] : 0u; }
uint console_word(uint i) { return i < uint(arena.words.length()) ? arena.words[i] : 0u; }
void console_set_word(uint i, uint x) { if (i < uint(arena.words.length())) arena.words[i] = x; }
bool console_not(bool x) { return !x; }
int console_not(int x) { return ~x; }
uint console_not(uint x) { return ~x; }
uint console_add(uint a, uint b) { return a + b; }
uint console_sub(uint a, uint b) { return a - b; }
uint console_within_limits_subtract(uint a, uint b) { return a - min(a, b); }
uint console_abs_diff(uint a, uint b) { return max(a, b) - min(a, b); }
uint console_mul(uint a, uint b) { return a * b; }
uint console_div(uint a, uint b) { return a / b; }
uint console_rem(uint a, uint b) { return a % b; }
uint console_shl(uint value, uint shift) { return value << (shift & 31u); }
uint console_shr(uint value, uint shift) { return value >> (shift & 31u); }
int console_add(int a, int b) { return int(uint(a) + uint(b)); }
int console_sub(int a, int b) { return int(uint(a) - uint(b)); }
int console_mul(int a, int b) { return int(uint(a) * uint(b)); }
int console_shr(int value, uint shift) { return value >> (shift & 31u); }
int console_rem_euclid(int value, int divisor) {
    int remainder = value - (value / divisor) * divisor;
    return remainder < 0 ? (divisor < 0 ? remainder - divisor : remainder + divisor) : remainder;
}
"#;

const MAP_ACCESS: &str = r#"
uint console_extent(uint axis) { return axis < 3u ? params[axis] : 0u; }
uint console_index() {
    uvec3 id = gl_GlobalInvocationID;
    return id.x + params[0] * (id.y + params[1] * id.z);
}
uint console_input_len() { return params[4]; }
uint console_map_param(uint i) { return i < 2u ? params[6u + i] : 0u; }
uint console_map_word(uint i) { return i < params[4] ? console_word(params[3] + i) : 0u; }
"#;

const MAP_ENTRY: &str = r#"
void main() {
    if (any(greaterThanEqual(gl_GlobalInvocationID, uvec3(params[0], params[1], params[2]))))
        return;
    console_set_word(params[5] + console_index(), console_item());
}
"#;

const RANGE_END: &str = "console_range_end";
const MATCH_VALUE: &str = "console_match_value";

#[derive(Clone, Copy)]
pub(super) enum Dialect {
  Batch,
  Map,
}

pub(super) struct Source<'a> {
  pub(super) binding: &'a str,
  pub(super) body: &'a str,
}

enum ShaderError {
  Invalid(&'static str),
  Unexpected(String),
  Formatting(fmt::Error),
}

impl From<ShaderError> for io::Error {
  fn from(fault: ShaderError) -> Self {
    match fault {
      ShaderError::Invalid(message) => Self::new(io::ErrorKind::InvalidInput, message),
      ShaderError::Unexpected(message) => Self::new(io::ErrorKind::InvalidInput, message),
      ShaderError::Formatting(error) => Self::other(error),
    }
  }
}

impl From<fmt::Error> for ShaderError {
  fn from(error: fmt::Error) -> Self {
    Self::Formatting(error)
  }
}

pub(super) fn glsl(
  workgroup: [u32; 3],
  source: Source<'_>,
  dialect: Dialect,
) -> io::Result<String> {
  lower(workgroup, source, dialect).map_err(io::Error::from)
}

fn lower(
  [x, y, z]: [u32; 3],
  source: Source<'_>,
  dialect: Dialect,
) -> Result<String, ShaderError> {
  match [x, y, z] {
    [0, _, _] | [_, 0, _] | [_, _, 0] => {
      return Err(ShaderError::Invalid(
        "workgroup dimensions must be positive",
      ));
    }
    _ => {}
  }

  let tokens = tokenize(source.body)?;
  let mut parser = Parser {
    tokens: &tokens,
    binding: source.binding,
    dialect,
    expression_steps: Vec::new(),
  };
  let mut shader = format!(
    "#version 450\nlayout(local_size_x = {x}, local_size_y = {y}, local_size_z = {z}) in;\n{ACCESS}\n"
  );

  let body = match dialect {
    Dialect::Batch => {
      shader.push_str("void main() ");
      Body::Statements
    }
    Dialect::Map => {
      shader.push_str(MAP_ACCESS);
      shader.push_str("uint console_item() ");
      Body::TailValue
    }
  };
  parser.body(&mut shader, body)?;

  match parser.tokens {
    [] => {}
    [_, ..] => return Err(ShaderError::Invalid("expected one kernel body")),
  }

  match dialect {
    Dialect::Batch => {}
    Dialect::Map => shader.push_str(MAP_ENTRY),
  }

  Ok(shader)
}

fn tokenize(mut source: &str) -> Result<Vec<&str>, ShaderError> {
  let mut tokens = Vec::new();

  for _source_byte in source.bytes() {
    source = source.trim_start_matches(|character: char| character.is_ascii_whitespace());
    let first = match source.as_bytes() {
      [first, ..] => *first,
      [] => return Ok(tokens),
    };
    let width = token_width(source, first)?;
    let (token, rest) = tokenize_for_source_byte(source, width)?;

    tokens.push(token);
    source = rest;
  }

  Ok(tokens)
}

fn tokenize_for_source_byte(source: &str, width: u64) -> Result<(&str, &str), ShaderError> {
  let Ok(position) = index(width);
  let (token, rest) = source
    .split_at_checked(position)
    .ok_or(ShaderError::Invalid("invalid UTF-8 kernel token boundary"))?;

  match token {
    RANGE_END => return Err(ShaderError::Invalid("reserved kernel range name")),
    MATCH_VALUE => return Err(ShaderError::Invalid("reserved kernel match name")),
    _ => {}
  }

  Ok((token, rest))
}

fn token_width(source: &str, first: u8) -> Result<u64, ShaderError> {
  const TWO: &[&str] = &[
    "::", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "..", "=>",
  ];
  let letter = matches!(first, b'a'..=b'z' | b'A'..=b'Z' | b'_');
  let Ok(width) = match (
    bool::then_some(first.is_ascii_digit(), ()),
    bool::then_some(letter, ()),
  ) {
    (Some(()), _) => number_width(source),
    (None, Some(())) => fixed_index(
      source
        .bytes()
        .take_while(|byte| matches!(*byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_'))
        .count(),
    ),
    (None, None) => {
      let two_characters = TWO.iter().any(|&op| source.starts_with(op));
      return match (
        bool::then_some(two_characters, ()),
        bool::then_some(b"{}();:,.=+-*/%<>!&|^".contains(&first), ()),
      ) {
        (Some(()), _) => Ok(2),
        (None, Some(())) => Ok(1),
        (None, None) => Err(ShaderError::Unexpected(format!(
          "unsupported kernel token near {source:?}"
        ))),
      };
    }
  };
  Ok(width)
}

fn number_width(source: &str) -> Result<u64, Never> {
  let decimal = ["0x", "0b", "0o"]
    .into_iter()
    .all(|prefix| !source.starts_with(prefix));

  fixed_index(
    source
      .bytes()
      .zip(source.bytes().skip(1).chain([0]))
      .scan(0, |previous, (byte, next)| {
        let exponent_sign =
          matches!((decimal, *previous, byte), (true, b'e' | b'E', b'+' | b'-'));
        *previous = byte;
        let decimal_point = matches!((byte, next), (b'.', other) if other != b'.');
        bool::then_some(
          matches!((byte, decimal_point, exponent_sign), (b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_', _, _) | (_, true, _) | (_, _, true)),
          (),
        )
      })
      .count(),
  )
}

#[derive(Clone, Copy)]
enum Body {
  Statements,
  TailValue,
}

enum Statement {
  Body(Body),
  Else,
  MatchAlternative,
  EndMatch,
  UnsignedMatchArm,
  EndUnsignedMatch,
}

enum ArmPosition {
  First,
  Following,
}

enum Consumed {
  Matched,
  Absent,
}

struct Scalar(&'static str);

fn scalar_type(format: &str) -> Result<Scalar, ShaderError> {
  let name = match format {
    "u32" => "uint",
    "i32" => "int",
    "f32" => "precise float",
    "bool" => "bool",
    other => {
      return Err(ShaderError::Unexpected(format!(
        "unsupported kernel scalar type {other:?}"
      )));
    }
  };
  Ok(Scalar(name))
}

enum Expression<'a> {
  Read {
    minimum: u8,
  },
  Primary,
  Continue {
    minimum: u8,
  },
  Binary {
    minimum: u8,
    left: String,
    operator: &'a str,
  },
  Not,
  Negate,
  Group,
  Argument {
    call: String,
  },
}

struct Parser<'a> {
  tokens: &'a [&'a str],
  binding: &'a str,
  dialect: Dialect,
  expression_steps: Vec<Expression<'a>>,
}

impl<'a> Parser<'a> {
  fn next(&mut self) -> Result<&'a str, ShaderError> {
    let (first, rest) = self
      .tokens
      .split_first()
      .ok_or(ShaderError::Invalid("incomplete kernel body"))?;
    self.tokens = rest;
    Ok(first)
  }

  fn consume(&mut self, value: &str) -> Result<Consumed, Never> {
    Ok(match self.tokens {
      [first, rest @ ..] => match first.cmp(&value) {
        Ordering::Equal => {
          self.tokens = rest;
          Consumed::Matched
        }
        Ordering::Less | Ordering::Greater => Consumed::Absent,
      },
      [] => Consumed::Absent,
    })
  }

  fn require(&mut self, value: &str) -> Result<(), ShaderError> {
    let token = self.next()?;

    match token.cmp(value) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(ShaderError::Unexpected(format!(
        "expected {value:?}, found {token:?} in kernel"
      ))),
    }
  }

  fn begin_body(&mut self, out: &mut String) -> Result<(), ShaderError> {
    self.require("{")?;
    out.push_str("{\n");
    Ok(())
  }

  fn body(&mut self, out: &mut String, body: Body) -> Result<(), ShaderError> {
    self.begin_body(out)?;
    let mut pending = vec![Statement::Body(body)];

    for _step in self.tokens.iter().flat_map(|_| [(), ()]) {
      match pending.pop() {
        Some(Statement::Body(current)) => {
          self.body_for_flat_map(out, &mut pending, current)?;
        }
        Some(Statement::Else) => self.alternative(out, &mut pending)?,
        Some(Statement::MatchAlternative) => self.match_alternative(out, &mut pending)?,
        Some(Statement::EndMatch) => {
          let Ok(_comma) = self.consume(",");
          self.require("}")?;
          let Ok(_semicolon) = self.consume(";");
        }
        Some(Statement::UnsignedMatchArm) => {
          let Ok(_comma) = self.consume(",");
          self.unsigned_match_arm(out, &mut pending, ArmPosition::Following)?;
        }
        Some(Statement::EndUnsignedMatch) => {
          let Ok(_comma) = self.consume(",");
          self.require("}")?;
          let Ok(_semicolon) = self.consume(";");
          out.push_str("}\n");
        }
        None => return Ok(()),
      }
    }

    Err(ShaderError::Invalid("incomplete kernel body"))
  }

  fn body_for_flat_map(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
    current: Body,
  ) -> Result<(), ShaderError> {
    let Ok(ending) = self.consume("}");

    match ending {
      Consumed::Matched => out.push_str("}\n"),
      Consumed::Absent => {
        pending.push(Statement::Body(current));
        self.statement(out, current, pending)?;
      }
    }

    Ok(())
  }

  fn alternative(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    let Ok(alternative) = self.consume("else");

    match alternative {
      Consumed::Matched => {
        self.alternative_for_matched(out, pending)?;
      }
      Consumed::Absent => {}
    }

    Ok(())
  }

  fn alternative_for_matched(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    out.push_str("else ");

    match self.tokens {
      ["if", ..] => self.control(out, pending)?,
      _ => {
        self.begin_body(out)?;
        pending.push(Statement::Body(Body::Statements));
      }
    }

    Ok(())
  }

  fn control(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    let kind = self.next()?;
    let condition = self.expression()?;
    write!(out, "{kind} ({condition}) ")?;
    self.begin_body(out)?;

    Self::control_with_kind(pending, kind)
  }

  fn control_with_kind(pending: &mut Vec<Statement>, kind: &str) -> Result<(), ShaderError> {
    match kind {
      "if" => pending.push(Statement::Else),
      _ => {}
    }

    pending.push(Statement::Body(Body::Statements));
    Ok(())
  }

  fn range_loop(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    self.require("for")?;
    let index = self.next()?;
    self.require("in")?;
    let start = self.range_loop_start_token()?;
    self.range_loop_begin_body(out, pending, index, start)
  }

  fn range_loop_start_token(&mut self) -> Result<String, ShaderError> {
    let start_token = self.next()?;

    match (start_token.as_bytes(), start_token.strip_suffix("u32")) {
      ([b'0'..=b'9', ..], Some(_)) => {}
      _ => {
        return Err(ShaderError::Invalid(
          "kernel range must start at a u32 literal",
        ));
      }
    }

    self.require("..")?;
    literal(start_token)
  }

  fn range_loop_begin_body(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
    index: &str,
    start: String,
  ) -> Result<(), ShaderError> {
    let end = self.expression()?;
    write!(
      out,
      "for (uint {RANGE_END} = uint({end}), {index} = {start}; {index} < {RANGE_END}; ++{index}) "
    )?;
    self.begin_body(out)?;
    pending.push(Statement::Body(Body::Statements));

    Ok(())
  }

  fn match_statement(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    self.require("match")?;
    let value = self.expression()?;

    match self.tokens {
      [".", "then_some", ..] => self.conditional_match(out, pending, &value),
      ["{", ..] => self.write_unsigned_match(out, pending, value),
      _ => Err(ShaderError::Invalid(
        "expected a conditional or unsigned integer match",
      )),
    }
  }

  fn write_unsigned_match(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
    value: String,
  ) -> Result<(), ShaderError> {
    self.require("{")?;
    writeln!(out, "{{\nuint {MATCH_VALUE} = {value};")?;
    self.unsigned_match_arm(out, pending, ArmPosition::First)
  }

  fn unsigned_match_arm(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
    position: ArmPosition,
  ) -> Result<(), ShaderError> {
    let pattern = self.next()?;

    match (position, pattern) {
      (ArmPosition::First, "_") => {
        return Err(ShaderError::Invalid(
          "kernel integer match must start with a literal",
        ));
      }
      (ArmPosition::Following, "_") => {
        out.push_str("else ");
        pending.push(Statement::EndUnsignedMatch);
      }
      (arm, value) => {
        let label = Self::unsigned_match_arm_label(value)?;
        let branch = match arm {
          ArmPosition::First => "if",
          ArmPosition::Following => "else if",
        };

        write!(out, "{branch} ({MATCH_VALUE} == {label}) ")?;
        pending.push(Statement::UnsignedMatchArm);
      }
    }

    self.unsigned_match_arm_begin_body(out, pending)
  }

  fn unsigned_match_arm_label(value: &str) -> Result<String, ShaderError> {
    match value.strip_suffix("u32").map(str::as_bytes) {
      Some([b'0'..=b'9', ..]) => {}
      Some(_) | None => {
        return Err(ShaderError::Invalid(
          "kernel integer match expects a u32 literal",
        ));
      }
    }

    literal(value)
  }

  fn unsigned_match_arm_begin_body(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    self.require("=>")?;
    self.begin_body(out)?;
    pending.push(Statement::Body(Body::Statements));

    Ok(())
  }

  fn conditional_match(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
    condition: &str,
  ) -> Result<(), ShaderError> {
    for token in [
      ".",
      "then_some",
      "(",
      "(",
      ")",
      ")",
      "{",
      "Some",
      "(",
      "(",
      ")",
      ")",
      "=>",
    ] {
      self.require(token)?;
    }

    write!(out, "if ({condition}) ")?;
    self.begin_body(out)?;
    pending.push(Statement::MatchAlternative);
    pending.push(Statement::Body(Body::Statements));

    Ok(())
  }

  fn match_alternative(
    &mut self,
    out: &mut String,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    let Ok(_comma) = self.consume(",");
    self.require("None")?;
    self.require("=>")?;
    out.push_str("else ");
    self.begin_body(out)?;
    pending.push(Statement::EndMatch);
    pending.push(Statement::Body(Body::Statements));

    Ok(())
  }

  fn binding(&mut self, out: &mut String) -> Result<(), ShaderError> {
    self.require("let")?;
    let Ok(success) = self.consume("Ok");

    match success {
      Consumed::Matched => self.result_binding(out),
      Consumed::Absent => {
        let Ok(_mutable) = self.consume("mut");
        let name = self.next()?;
        let scalar = self.binding_scalar()?;
        self.write_binding(out, name, scalar)
      }
    }
  }

  fn binding_scalar(&mut self) -> Result<Scalar, ShaderError> {
    self.require(":")?;
    let given = self.next()?;
    scalar_type(given)
  }

  fn result_binding(&mut self, out: &mut String) -> Result<(), ShaderError> {
    self.require("(")?;
    let Ok(unit) = self.consume("(");

    match unit {
      Consumed::Matched => self.result_binding_for_matched(out),
      Consumed::Absent => {
        let Ok(_mutable) = self.consume("mut");
        let name = self.next()?;

        self.result_binding_token()?;

        self.result_binding_scalar_type(out, name)
      }
    }
  }

  fn result_binding_for_matched(&mut self, out: &mut String) -> Result<(), ShaderError> {
    for token in [")", ")", "="] {
      self.require(token)?;
    }

    let call = self.expression()?;
    self.require(";")?;
    writeln!(out, "{call};")?;
    Ok(())
  }

  fn result_binding_token(&mut self) -> Result<(), ShaderError> {
    for token in [")", ":", "Result", "<"] {
      self.require(token)?;
    }

    Ok(())
  }

  fn result_binding_scalar_type(
    &mut self,
    out: &mut String,
    name: &str,
  ) -> Result<(), ShaderError> {
    let given = self.next()?;
    let scalar = scalar_type(given)?;

    for token in [",", "Never", ">"] {
      self.require(token)?;
    }

    self.write_binding(out, name, scalar)
  }

  fn write_binding(
    &mut self,
    out: &mut String,
    name: &str,
    scalar: Scalar,
  ) -> Result<(), ShaderError> {
    self.require("=")?;
    let value = self.expression()?;
    self.require(";")?;
    writeln!(out, "{} {name} = {value};", scalar.0)?;
    Ok(())
  }

  fn statement(
    &mut self,
    out: &mut String,
    body: Body,
    pending: &mut Vec<Statement>,
  ) -> Result<(), ShaderError> {
    match (self.tokens, self.dialect) {
      (["let", ..], _) => self.binding(out)?,
      (["if" | "while", ..], _) => self.control(out, pending)?,
      (["for", ..], _) => self.range_loop(out, pending)?,
      (["match", ..], _) => self.match_statement(out, pending)?,
      (["return", ..], Dialect::Map) => {
        let value = self.statement_expression()?;
        writeln!(out, "return {value};")?;
      }
      (["return" | "break" | "continue", ..], _) => {
        self.statement_kind(out)?;
      }
      _ => {
        let left = self.expression()?;

        match (body, self.tokens) {
          (Body::TailValue, ["}", ..]) => {
            writeln!(out, "return {left};")?;
            return Ok(());
          }
          (Body::Statements, _) | (Body::TailValue, _) => {}
        }

        out.push_str(&left);

        self.statement_tokens(out)?;

        self.require(";")?;
        out.push_str(";\n");
      }
    }

    Ok(())
  }

  fn statement_expression(&mut self) -> Result<String, ShaderError> {
    self.next()?;
    let value = self.expression()?;
    self.require(";")?;
    Ok(value)
  }

  fn statement_kind(&mut self, out: &mut String) -> Result<(), ShaderError> {
    let kind = self.next()?;
    self.require(";")?;
    writeln!(out, "{kind};")?;
    Ok(())
  }

  fn statement_tokens(&mut self, out: &mut String) -> Result<(), ShaderError> {
    match self.tokens {
      [
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=",
        ..,
      ] => {
        let operator = self.next()?;
        let right = self.expression()?;
        write!(out, " {operator} {right}")?;
      }
      _ => {}
    }

    Ok(())
  }

  fn expression(&mut self) -> Result<String, ShaderError> {
    let mut pending = std::mem::take(&mut self.expression_steps);
    pending.push(Expression::Read { minimum: 1 });
    let mut value = String::new();

    for _step in self.tokens.iter().flat_map(|_| [(); 6]) {
      match pending.pop() {
        Some(Expression::Read { minimum }) => {
          pending.push(Expression::Continue { minimum });
          pending.push(Expression::Primary);
        }
        Some(Expression::Primary) => self.primary(&mut pending, &mut value)?,
        Some(Expression::Continue { minimum }) => {
          self.continue_expression(minimum, &mut pending, &mut value)?;
        }
        Some(Expression::Binary {
          minimum,
          left,
          operator,
        }) => {
          value = format!("({left} {operator} {value})");
          pending.push(Expression::Continue { minimum });
        }
        Some(Expression::Not) => value = format!("console_not({value})"),
        Some(Expression::Negate) => value = format!("(-{value})"),
        Some(Expression::Group) => self.require(")")?,
        Some(Expression::Argument { mut call }) => {
          call.push_str(&value);
          let Ok(separator) = self.consume(",");

          match (separator, self.tokens) {
            (Consumed::Matched, [")", ..]) | (Consumed::Absent, _) => {
              self.require(")")?;
              call.push(')');
              value = call;
            }
            (Consumed::Matched, _) => {
              call.push_str(", ");
              pending.push(Expression::Argument { call });
              pending.push(Expression::Read { minimum: 1 });
            }
          }
        }
        None => {
          self.expression_steps = pending;
          return Ok(value);
        }
      }
    }

    Err(ShaderError::Invalid("incomplete kernel expression"))
  }

  fn continue_expression(
    &mut self,
    minimum: u8,
    pending: &mut Vec<Expression<'a>>,
    value: &mut String,
  ) -> Result<(), ShaderError> {
    let operator = match self.tokens {
      [operator, ..] => *operator,
      [] => return Ok(()),
    };
    let priority: u8 = match operator {
      "||" => 1,
      "&&" => 2,
      "==" | "!=" | "<" | ">" | "<=" | ">=" => 3,
      "|" => 4,
      "^" => 5,
      "&" => 6,
      "<<" | ">>" => 7,
      "+" | "-" => 8,
      "*" | "/" | "%" => 9,
      "as" => 10,
      _ => return Ok(()),
    };

    match priority.cmp(&minimum) {
      Ordering::Equal | Ordering::Greater => {}
      Ordering::Less => return Ok(()),
    }

    self.next()?;

    match operator {
      "as" => {
        let scalar_type = self.next()?;
        let constructor = Self::continue_expression_constructor(scalar_type)?;
        *value = format!("{constructor}({value})");
        pending.push(Expression::Continue { minimum });
      }
      _ => {
        pending.push(Expression::Binary {
          minimum,
          left: std::mem::take(value),
          operator,
        });
        pending.push(Expression::Read {
          minimum: priority.within_limits_add(1),
        });
      }
    }

    Ok(())
  }

  fn continue_expression_constructor(scalar_type: &str) -> Result<&str, ShaderError> {
    Ok(match scalar_type {
      "u32" => "uint",
      "i32" => "int",
      "f32" => "float",
      ty => {
        return Err(ShaderError::Unexpected(format!(
          "unsupported kernel cast to {ty:?}"
        )));
      }
    })
  }

  fn primary(
    &mut self,
    pending: &mut Vec<Expression<'a>>,
    value: &mut String,
  ) -> Result<(), ShaderError> {
    let token = self.next()?;

    match token {
      "(" => {
        pending.push(Expression::Group);
        pending.push(Expression::Read { minimum: 1 });
      }
      "!" => {
        pending.push(Expression::Not);
        pending.push(Expression::Primary);
      }
      "-" => {
        pending.push(Expression::Negate);
        pending.push(Expression::Primary);
      }
      "WordAt" => self.begin_call("uint", pending, value)?,
      "::" => {
        self.require("core")?;
        self.require("::")?;
        self.require("primitive")?;
        self.require("::")?;
        let scalar = self.next()?;
        let provided = self.scalar_function(scalar)?;
        let callee = provided.ok_or(ShaderError::Invalid(
          "expected a portable primitive operation",
        ))?;
        self.begin_call(callee, pending, value)?;
      }
      name => {
        let function = match name.cmp(self.binding) {
          Ordering::Equal => {
            self.require(".")?;
            let field = self.next()?;
            let accessor = self.accessor(field)?;
            Some(accessor)
          }
          Ordering::Less | Ordering::Greater => self.scalar_function(name)?,
        };

        match function {
          Some(callee) => self.begin_call(callee, pending, value)?,
          None => {
            let literal = atom(name)?;
            *value = literal;
          }
        }
      }
    }

    Ok(())
  }

  fn begin_call(
    &mut self,
    function: &str,
    pending: &mut Vec<Expression<'a>>,
    value: &mut String,
  ) -> Result<(), ShaderError> {
    self.require("(")?;
    let Ok(ending) = self.consume(")");
    let mut call = format!("{function}(");

    match ending {
      Consumed::Matched => {
        call.push(')');
        *value = call;
      }
      Consumed::Absent => {
        pending.push(Expression::Argument { call });
        pending.push(Expression::Read { minimum: 1 });
      }
    }

    Ok(())
  }

  fn accessor(&self, field: &str) -> Result<&'static str, ShaderError> {
    match (self.dialect, field) {
      (_, "id") => Ok("console_id"),
      (Dialect::Map, "extent") => Ok("console_extent"),
      (Dialect::Map, "index") => Ok("console_index"),
      (Dialect::Map, "input_len") => Ok("console_input_len"),
      (Dialect::Map, "param") => Ok("console_map_param"),
      (Dialect::Map, "word") => Ok("console_map_word"),
      (Dialect::Batch, "param") => Ok("console_param"),
      (Dialect::Batch, "word") => Ok("console_word"),
      (Dialect::Batch, "set_word") => Ok("console_set_word"),
      (_, unknown) => Err(ShaderError::Unexpected(format!(
        "unknown kernel invocation accessor {unknown:?}"
      ))),
    }
  }

  fn scalar_function(&mut self, scalar: &str) -> Result<Option<&'static str>, ShaderError> {
    match (scalar, self.tokens) {
      ("u32", ["::", ..]) => {
        self.next()?;
        let operation = self.next()?;

        match operation {
          "wrapping_add" => Ok(Some("console_add")),
          "wrapping_sub" => Ok(Some("console_sub")),
          "within_limits_subtract" | "saturating_sub" => {
            Ok(Some("console_within_limits_subtract"))
          }
          "abs_diff" => Ok(Some("console_abs_diff")),
          "wrapping_mul" => Ok(Some("console_mul")),
          "wrapping_div" => Ok(Some("console_div")),
          "wrapping_rem" => Ok(Some("console_rem")),
          "wrapping_shl" => Ok(Some("console_shl")),
          "wrapping_shr" => Ok(Some("console_shr")),
          "max" => Ok(Some("max")),
          "min" => Ok(Some("min")),
          "cast_signed" => Ok(Some("int")),
          "from" => Ok(Some("uint")),
          _ => Err(ShaderError::Unexpected(format!(
            "unsupported kernel integer operation {operation:?}"
          ))),
        }
      }
      ("i32", ["::", ..]) => {
        self.next()?;
        let operation = self.next()?;

        match operation {
          "wrapping_add" => Ok(Some("console_add")),
          "wrapping_sub" => Ok(Some("console_sub")),
          "wrapping_mul" => Ok(Some("console_mul")),
          "wrapping_shr" => Ok(Some("console_shr")),
          "rem_euclid" => Ok(Some("console_rem_euclid")),
          "clamp" => Ok(Some("clamp")),
          "cast_unsigned" => Ok(Some("uint")),
          _ => Err(ShaderError::Unexpected(format!(
            "unsupported kernel signed integer operation {operation:?}"
          ))),
        }
      }
      ("f32", ["::", ..]) => {
        self.next()?;
        let operation = self.next()?;

        Self::scalar_function_unexpected(operation)
      }
      _ => Ok(None),
    }
  }

  fn scalar_function_unexpected(operation: &str) -> Result<Option<&'static str>, ShaderError> {
    match operation {
      "to_bits" => Ok(Some("floatBitsToUint")),
      "from_bits" => Ok(Some("uintBitsToFloat")),
      _ => Err(ShaderError::Unexpected(format!(
        "unsupported kernel float operation {operation:?}"
      ))),
    }
  }
}

fn atom(token: &str) -> Result<String, ShaderError> {
  match token.as_bytes() {
    [b'0'..=b'9', ..] => literal(token),
    [b'A'..=b'Z' | b'a'..=b'z' | b'_', ..] => Ok(token.to_owned()),
    _ => Err(ShaderError::Unexpected(format!(
      "unsupported expression starting with {token:?}"
    ))),
  }
}

fn literal(number: &str) -> Result<String, ShaderError> {
  let normalized = number.replace('_', "");
  let (digits, suffix) = match (
    normalized.strip_suffix("u32"),
    normalized.strip_suffix("i32"),
    normalized.strip_suffix("f32"),
  ) {
    (Some(value), _, _) => (value, "u"),
    (None, Some(value), _) => (value, ""),
    (None, None, Some(value)) => {
      let fractional = value.contains(['.', 'e', 'E']).then(|| value.to_owned());

      return Ok(match fractional {
        Some(spelling) => spelling,
        None => format!("{value}.0"),
      });
    }
    (None, None, None) => (normalized.as_str(), ""),
  };

  match (digits.strip_prefix("0b"), digits.strip_prefix("0o")) {
    (Some(binary), _) => {
      let value = u32::from_str_radix(binary, 2)
        .map_err(|_| ShaderError::Invalid("invalid binary kernel literal"))?;
      Ok(format!("{value}{suffix}"))
    }
    (None, Some(octal)) => {
      let value = u32::from_str_radix(octal, 8)
        .map_err(|_| ShaderError::Invalid("invalid octal kernel literal"))?;
      Ok(format!("{value}{suffix}"))
    }
    (None, None) => Ok(format!("{digits}{suffix}")),
  }
}

#[cfg(test)]
mod tests {
  use super::{Dialect, Source, glsl};
  use std::io;

  #[test]
  fn both_subtraction_names_produce_the_same_shader() -> io::Result<()> {
    let translate = |body| {
      glsl(
        [1, 1, 1],
        Source {
          binding: "item",
          body,
        },
        Dialect::Map,
      )
    };
    let current = translate("{ u32::within_limits_subtract(3u32, 5u32) }")?;
    let original = translate("{ u32::saturating_sub(3u32, 5u32) }")?;
    assert_eq!(current, original);
    assert!(current.contains("return console_within_limits_subtract(3u, 5u);"));
    Ok(())
  }
}
