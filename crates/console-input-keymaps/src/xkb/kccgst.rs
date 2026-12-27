pub(crate) use ast::MergeMode;

#[macro_use]
mod macros;
pub(crate) mod ast;
pub(crate) mod ast_cache;
pub(crate) mod embedder;
mod expr;
pub(crate) mod includer;
pub(crate) mod lexer;
pub(crate) use token::Token;
pub(crate) mod parser;
pub(crate) mod resolver;
mod token;
