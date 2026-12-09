//! A small, dependency-free WorldEdit-style expression engine.
//!
//! The engine is deliberately self-contained: it parses the documented
//! WorldEdit expression grammar into a tree and interprets that tree with
//! bounded step, depth, output and deadline budgets. It is the foundation for
//! `//calculate`, `//generate` and `//deform`; those commands call
//! [`Expression::parse`] once and then [`Expression::eval`] per block.
//!
//! # Grammar
//!
//! ```text
//! sequence    := assignment (',' assignment)*
//! assignment  := ternary (('=' | '+=' | '-=' | '*=' | '/=' | '%=' | '^=') assignment)?
//! ternary     := logical_or ('?' assignment ':' assignment)?
//! logical_or  := logical_and ('||' logical_and)*
//! logical_and := equality ('&&' equality)*
//! equality    := comparison (('==' | '!=') comparison)*
//! comparison  := additive (('<' | '<=' | '>' | '>=') additive)*
//! additive    := multiplicative (('+' | '-') multiplicative)*
//! multiplicative := unary (('*' | '/' | '%') unary)*
//! unary       := ('-' | '+' | '!') unary | power
//! power       := postfix ('^' unary)?
//! postfix     := primary ('!' | '++' | '--')*
//! primary     := number | string | 'true' | 'false' | identifier | call | '(' sequence ')'
//! ```
//!
//! `^` is right-associative and binds tighter than unary minus, so `-2^2` is
//! `-(2^2)`. `//` line comments and `/* ... */` block comments are accepted.
//!
//! # Values
//!
//! Expressions normally evaluate to numbers, but the interpreter also carries
//! booleans and strings and a `vec3` value so the same engine can serve the
//! scripted/generation surface. Arithmetic on vectors is element-wise, and a
//! scalar multiplies, divides or raises a vector component-wise.
//!
//! # Limits
//!
//! Parsing caps the source at [`MAX_SOURCE_BYTES`], the tree at [`MAX_NODES`]
//! and recursion at [`MAX_PARSE_DEPTH`]. Evaluation is bounded by
//! [`EvalContext`]'s step, depth, output and optional wall-clock deadline
//! limits. Every failure is returned as a typed [`ExpressionError`].

use std::collections::HashMap;
use std::fmt;
use std::time::{Duration, Instant};

use glam::DVec3;

/// Maximum accepted source length, in bytes.
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
/// Maximum number of AST nodes a source may produce.
pub const MAX_NODES: usize = 65_536;
/// Maximum parser recursion depth.
pub const MAX_PARSE_DEPTH: usize = 128;

const DEFAULT_MAX_STEPS: u64 = 10_000;
const DEFAULT_MAX_DEPTH: usize = 64;
const DEFAULT_MAX_OUTPUT_LEN: usize = 1_048_576;

/// A typed expression failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpressionError {
    /// The source could not be tokenised or parsed.
    Parse {
        /// Human-readable reason.
        message: String,
        /// Byte offset into the source where the problem was found.
        position: usize,
    },
    /// A variable was read before it was assigned or supplied.
    UnknownVariable(String),
    /// A call named a function the engine does not provide.
    UnknownFunction(String),
    /// A division or remainder by zero.
    DivisionByZero,
    /// The evaluation step budget was exhausted.
    StepLimit {
        /// The configured limit.
        limit: u64,
    },
    /// The recursion/value-depth budget was exhausted.
    DepthLimit {
        /// The configured limit.
        limit: usize,
    },
    /// A string value grew beyond the configured output budget.
    OutputLimit {
        /// The configured limit.
        limit: usize,
    },
    /// The wall-clock deadline passed.
    DeadlineExceeded,
    /// An operation received a value of the wrong type.
    TypeError(String),
}

impl ExpressionError {
    fn parse(message: impl Into<String>, position: usize) -> Self {
        Self::Parse {
            message: message.into(),
            position,
        }
    }
}

impl fmt::Display for ExpressionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { message, position } => {
                write!(f, "parse error at byte {position}: {message}")
            }
            Self::UnknownVariable(name) => write!(f, "unknown variable `{name}`"),
            Self::UnknownFunction(name) => write!(f, "unknown function `{name}`"),
            Self::DivisionByZero => write!(f, "division by zero"),
            Self::StepLimit { limit } => write!(f, "expression step limit of {limit} exceeded"),
            Self::DepthLimit { limit } => write!(f, "expression depth limit of {limit} exceeded"),
            Self::OutputLimit { limit } => {
                write!(f, "expression output limit of {limit} bytes exceeded")
            }
            Self::DeadlineExceeded => write!(f, "expression deadline exceeded"),
            Self::TypeError(message) => write!(f, "type error: {message}"),
        }
    }
}

impl std::error::Error for ExpressionError {}

/// A runtime value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A double-precision number.
    Number(f64),
    /// A three-component vector.
    Vector3(DVec3),
    /// A boolean.
    Bool(bool),
    /// A string.
    String(String),
}

impl Value {
    /// The value's numeric form, coercing booleans to `1`/`0`.
    pub fn as_number(&self) -> Result<f64, ExpressionError> {
        match self {
            Self::Number(value) => Ok(*value),
            Self::Bool(value) => Ok(if *value { 1.0 } else { 0.0 }),
            Self::Vector3(_) => Err(ExpressionError::TypeError(
                "expected a number, found a vector".to_owned(),
            )),
            Self::String(_) => Err(ExpressionError::TypeError(
                "expected a number, found a string".to_owned(),
            )),
        }
    }

    /// The value's boolean form. Zero, `false`, an empty string and a zero
    /// vector are false; everything else is true.
    pub fn as_bool(&self) -> bool {
        match self {
            Self::Number(value) => *value != 0.0 && !value.is_nan(),
            Self::Bool(value) => *value,
            Self::Vector3(value) => *value != DVec3::ZERO,
            Self::String(value) => !value.is_empty(),
        }
    }

    /// The value's vector form, accepting a scalar as a uniform vector.
    pub fn as_vector3(&self) -> Result<DVec3, ExpressionError> {
        match self {
            Self::Vector3(value) => Ok(*value),
            Self::Number(value) => Ok(DVec3::splat(*value)),
            Self::Bool(value) => Ok(DVec3::splat(if *value { 1.0 } else { 0.0 })),
            Self::String(_) => Err(ExpressionError::TypeError(
                "expected a vector, found a string".to_owned(),
            )),
        }
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Number(value as f64)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<DVec3> for Value {
    fn from(value: DVec3) -> Self {
        Self::Vector3(value)
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(value) => {
                if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
                    write!(f, "{}", *value as i64)
                } else {
                    write!(f, "{value}")
                }
            }
            Self::Vector3(value) => write!(f, "({}, {}, {})", value.x, value.y, value.z),
            Self::Bool(value) => write!(f, "{value}"),
            Self::String(value) => write!(f, "{value}"),
        }
    }
}

/// A parsed, reusable expression.
#[derive(Clone, Debug)]
pub struct Expression {
    root: Expr,
    source: String,
}

impl Expression {
    /// Parse a source string. The result can be evaluated many times.
    pub fn parse(source: &str) -> Result<Self, ExpressionError> {
        if source.len() > MAX_SOURCE_BYTES {
            return Err(ExpressionError::parse(
                format!(
                    "source is {} bytes, limit is {MAX_SOURCE_BYTES}",
                    source.len()
                ),
                0,
            ));
        }
        if source.trim().is_empty() {
            return Err(ExpressionError::parse("empty expression", 0));
        }
        let tokens = Lexer::new(source).tokenize()?;
        let mut parser = Parser::new(tokens);
        let root = parser.parse_program()?;
        Ok(Self {
            root,
            source: source.to_owned(),
        })
    }

    /// Evaluate the expression against `context`.
    ///
    /// Each call starts a fresh step counter and value depth; the context's
    /// variable table, RNG stream and configured limits persist between calls.
    pub fn eval(&self, context: &mut EvalContext) -> Result<Value, ExpressionError> {
        let mut evaluator = Evaluator {
            context,
            steps: 0,
            depth: 0,
        };
        evaluator.eval(&self.root)
    }

    /// The source this expression was parsed from.
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// Parse and evaluate a source string with a default [`EvalContext`].
///
/// Use [`Expression::parse`] plus [`Expression::eval`] when the expression is
/// reused or the context needs variables, seeds or tighter limits.
pub fn eval_str(source: &str) -> Result<Value, ExpressionError> {
    Expression::parse(source)?.eval(&mut EvalContext::new())
}

/// Variables, randomness and budgets for one or more evaluations.
#[derive(Clone, Debug)]
pub struct EvalContext {
    variables: HashMap<String, Value>,
    rng_state: u64,
    max_steps: u64,
    max_depth: usize,
    max_output_len: usize,
    deadline: Option<Instant>,
}

impl Default for EvalContext {
    fn default() -> Self {
        Self::new()
    }
}

impl EvalContext {
    /// A context with default limits, no variables and a fixed seed.
    pub fn new() -> Self {
        Self {
            variables: HashMap::new(),
            rng_state: default_seed(),
            max_steps: DEFAULT_MAX_STEPS,
            max_depth: DEFAULT_MAX_DEPTH,
            max_output_len: DEFAULT_MAX_OUTPUT_LEN,
            deadline: None,
        }
    }

    /// A context whose `random()`/`randint()` stream starts from `seed`.
    pub fn with_seed(seed: u64) -> Self {
        let mut context = Self::new();
        context.set_seed(seed);
        context
    }

    /// Replace the random seed. A zero seed is remapped so the stream never
    /// sticks at zero.
    pub fn set_seed(&mut self, seed: u64) {
        self.rng_state = if seed == 0 { default_seed() } else { seed };
    }

    /// Set a variable, creating it when absent.
    pub fn set_variable(&mut self, name: impl Into<String>, value: impl Into<Value>) {
        self.variables.insert(name.into(), value.into());
    }

    /// Builder form of [`Self::set_variable`].
    pub fn with_variable(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.set_variable(name, value);
        self
    }

    /// The current value of `name`, if it exists.
    pub fn get_variable(&self, name: &str) -> Option<&Value> {
        self.variables.get(name)
    }

    /// Remove a variable, returning its value when present.
    pub fn remove_variable(&mut self, name: &str) -> Option<Value> {
        self.variables.remove(name)
    }

    /// Remove every variable.
    pub fn clear_variables(&mut self) {
        self.variables.clear();
    }

    /// The number of variables currently defined.
    pub fn variable_count(&self) -> usize {
        self.variables.len()
    }

    /// Set `x`, `y` and `z` for a generation/deform pass.
    pub fn set_xyz(&mut self, x: f64, y: f64, z: f64) {
        self.set_variable("x", x);
        self.set_variable("y", y);
        self.set_variable("z", z);
    }

    /// Set the maximum evaluated AST nodes (and loop iterations, once the
    /// statement forms land). Zero makes every evaluation fail.
    pub fn set_max_steps(&mut self, max_steps: u64) {
        self.max_steps = max_steps;
    }

    /// The configured step limit.
    pub fn max_steps(&self) -> u64 {
        self.max_steps
    }

    /// Set the maximum recursion depth inside one evaluation.
    pub fn set_max_depth(&mut self, max_depth: usize) {
        self.max_depth = max_depth;
    }

    /// The configured depth limit.
    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Set the maximum byte length of any produced string value.
    pub fn set_max_output_len(&mut self, max_output_len: usize) {
        self.max_output_len = max_output_len;
    }

    /// The configured output-length limit.
    pub fn max_output_len(&self) -> usize {
        self.max_output_len
    }

    /// Set an absolute deadline. `None` disables the wall-clock check.
    pub fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
    }

    /// Set a deadline relative to now.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.deadline = Some(Instant::now() + timeout);
    }

    /// The configured deadline, if any.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    fn next_u64(&mut self) -> u64 {
        // xorshift64*: small, deterministic and dependency-free.
        let mut state = self.rng_state;
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        self.rng_state = state;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A uniform value in `[0, 1)` from the deterministic stream.
    pub fn next_random(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        bits as f64 / (1u64 << 53) as f64
    }

    /// A uniform integer in `[0, bound)`. A non-positive bound yields zero.
    pub fn next_randint(&mut self, bound: u32) -> u32 {
        if bound == 0 {
            0
        } else {
            (self.next_u64() % u64::from(bound)) as u32
        }
    }
}

fn default_seed() -> u64 {
    0x9E37_79B9_7F4A_7C15
}

fn constant(name: &str) -> Option<Value> {
    match name {
        "pi" => Some(Value::Number(std::f64::consts::PI)),
        "e" => Some(Value::Number(std::f64::consts::E)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum TokenKind {
    Number(f64),
    String(String),
    Ident(String),
    True,
    False,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    PlusPlus,
    MinusMinus,
    Eq,
    EqEq,
    BangEq,
    Less,
    LessEq,
    Greater,
    GreaterEq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    CaretEq,
    AndAnd,
    OrOr,
    Question,
    Colon,
    Comma,
    LParen,
    RParen,
    Eof,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    start: usize,
}

struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            pos: 0,
        }
    }

    fn tokenize(mut self) -> Result<Vec<Token>, ExpressionError> {
        let mut tokens = Vec::new();
        loop {
            self.skip_trivia()?;
            let start = self.pos;
            let Some(byte) = self.peek() else {
                tokens.push(Token {
                    kind: TokenKind::Eof,
                    start,
                });
                return Ok(tokens);
            };
            let kind = match byte {
                b'0'..=b'9' => self.number()?,
                b'.' if self.peek_at(1).is_some_and(|b| b.is_ascii_digit()) => self.number()?,
                b'"' => self.string()?,
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.ident(),
                _ => self.operator()?,
            };
            tokens.push(Token { kind, start });
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn skip_trivia(&mut self) -> Result<(), ExpressionError> {
        loop {
            match self.peek() {
                Some(b) if b.is_ascii_whitespace() => {
                    self.pos += 1;
                }
                Some(b'/') if self.peek_at(1) == Some(b'/') => {
                    while let Some(byte) = self.peek() {
                        if byte == b'\n' {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                Some(b'/') if self.peek_at(1) == Some(b'*') => {
                    let start = self.pos;
                    self.pos += 2;
                    loop {
                        match self.peek() {
                            None => {
                                return Err(ExpressionError::parse(
                                    "unterminated block comment",
                                    start,
                                ));
                            }
                            Some(b'*') if self.peek_at(1) == Some(b'/') => {
                                self.pos += 2;
                                break;
                            }
                            Some(_) => self.pos += 1,
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn number(&mut self) -> Result<TokenKind, ExpressionError> {
        let start = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let exponent = self.pos;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(ExpressionError::parse("malformed exponent", exponent));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        let text = &self.source[start..self.pos];
        text.parse::<f64>()
            .map(TokenKind::Number)
            .map_err(|_| ExpressionError::parse("invalid number literal", start))
    }

    fn string(&mut self) -> Result<TokenKind, ExpressionError> {
        let start = self.pos;
        self.pos += 1;
        let mut value = String::new();
        loop {
            match self.bump() {
                None => {
                    return Err(ExpressionError::parse("unterminated string literal", start));
                }
                Some(b'"') => return Ok(TokenKind::String(value)),
                Some(b'\\') => {
                    let escape_at = self.pos;
                    let Some(escaped) = self.bump() else {
                        return Err(ExpressionError::parse(
                            "unterminated string escape",
                            escape_at,
                        ));
                    };
                    match escaped {
                        b'\\' => value.push('\\'),
                        b'"' => value.push('"'),
                        b'\'' => value.push('\''),
                        b'n' => value.push('\n'),
                        b'r' => value.push('\r'),
                        b't' => value.push('\t'),
                        b'0' => value.push('\0'),
                        _ => {
                            return Err(ExpressionError::parse(
                                "unsupported string escape",
                                escape_at,
                            ));
                        }
                    }
                }
                Some(byte) => value.push(byte as char),
            }
        }
    }

    fn ident(&mut self) -> TokenKind {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            self.pos += 1;
        }
        match &self.source[start..self.pos] {
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            name => TokenKind::Ident(name.to_owned()),
        }
    }

    fn operator(&mut self) -> Result<TokenKind, ExpressionError> {
        let start = self.pos;
        let two = |a: u8, b: u8| self.peek() == Some(a) && self.peek_at(1) == Some(b);
        let kind = if two(b'+', b'+') {
            self.pos += 2;
            TokenKind::PlusPlus
        } else if two(b'-', b'-') {
            self.pos += 2;
            TokenKind::MinusMinus
        } else if two(b'+', b'=') {
            self.pos += 2;
            TokenKind::PlusEq
        } else if two(b'-', b'=') {
            self.pos += 2;
            TokenKind::MinusEq
        } else if two(b'*', b'=') {
            self.pos += 2;
            TokenKind::StarEq
        } else if two(b'/', b'=') {
            self.pos += 2;
            TokenKind::SlashEq
        } else if two(b'%', b'=') {
            self.pos += 2;
            TokenKind::PercentEq
        } else if two(b'^', b'=') {
            self.pos += 2;
            TokenKind::CaretEq
        } else if two(b'=', b'=') {
            self.pos += 2;
            TokenKind::EqEq
        } else if two(b'!', b'=') {
            self.pos += 2;
            TokenKind::BangEq
        } else if two(b'<', b'=') {
            self.pos += 2;
            TokenKind::LessEq
        } else if two(b'>', b'=') {
            self.pos += 2;
            TokenKind::GreaterEq
        } else if two(b'&', b'&') {
            self.pos += 2;
            TokenKind::AndAnd
        } else if two(b'|', b'|') {
            self.pos += 2;
            TokenKind::OrOr
        } else {
            self.pos += 1;
            match self.bytes[start] {
                b'+' => TokenKind::Plus,
                b'-' => TokenKind::Minus,
                b'*' => TokenKind::Star,
                b'/' => TokenKind::Slash,
                b'%' => TokenKind::Percent,
                b'^' => TokenKind::Caret,
                b'!' => TokenKind::Bang,
                b'=' => TokenKind::Eq,
                b'<' => TokenKind::Less,
                b'>' => TokenKind::Greater,
                b'?' => TokenKind::Question,
                b':' => TokenKind::Colon,
                b',' => TokenKind::Comma,
                b'(' => TokenKind::LParen,
                b')' => TokenKind::RParen,
                other => {
                    return Err(ExpressionError::parse(
                        format!("unexpected character `{}`", other as char),
                        start,
                    ));
                }
            }
        };
        Ok(kind)
    }
}

// ---------------------------------------------------------------------------
// AST and parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Expr {
    Number(f64),
    String(String),
    Bool(bool),
    Variable(String),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Assign(String, AssignOp, Box<Expr>),
    IncDec {
        name: String,
        delta: f64,
        postfix: bool,
    },
    Factorial(Box<Expr>),
    Call(String, Vec<Expr>),
    Sequence(Vec<Expr>),
}

#[derive(Clone, Copy, Debug)]
enum UnOp {
    Neg,
    Plus,
    Not,
}

#[derive(Clone, Copy, Debug)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

#[derive(Clone, Copy, Debug)]
enum AssignOp {
    Set,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
    nodes: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            depth: 0,
            nodes: 0,
        }
    }

    fn parse_program(&mut self) -> Result<Expr, ExpressionError> {
        let expr = self.parse_sequence()?;
        self.expect(&TokenKind::Eof)?;
        Ok(expr)
    }

    fn current(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    fn current_kind(&self) -> &TokenKind {
        &self.current().kind
    }

    fn advance(&mut self) -> Token {
        let token = self.current().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        token
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.current_kind() == kind {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind) -> Result<(), ExpressionError> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(ExpressionError::parse(
                format!("expected {kind:?}, found {:?}", self.current_kind()),
                self.current().start,
            ))
        }
    }

    fn node<T>(&mut self, value: T) -> Result<T, ExpressionError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(ExpressionError::parse(
                format!("expression exceeds {MAX_NODES} AST nodes"),
                self.current().start,
            ));
        }
        Ok(value)
    }

    fn enter(&mut self) -> Result<(), ExpressionError> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            return Err(ExpressionError::parse(
                format!("expression nesting exceeds {MAX_PARSE_DEPTH} levels"),
                self.current().start,
            ));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn parse_sequence(&mut self) -> Result<Expr, ExpressionError> {
        let mut items = vec![self.parse_assignment()?];
        while self.eat(&TokenKind::Comma) {
            items.push(self.parse_assignment()?);
        }
        if items.len() == 1 {
            Ok(items.pop().expect("one item"))
        } else {
            self.node(Expr::Sequence(items))
        }
    }

    fn parse_assignment(&mut self) -> Result<Expr, ExpressionError> {
        self.enter()?;
        let result = (|| {
            let left = self.parse_ternary()?;
            let op = match self.current_kind() {
                TokenKind::Eq => Some(AssignOp::Set),
                TokenKind::PlusEq => Some(AssignOp::Add),
                TokenKind::MinusEq => Some(AssignOp::Sub),
                TokenKind::StarEq => Some(AssignOp::Mul),
                TokenKind::SlashEq => Some(AssignOp::Div),
                TokenKind::PercentEq => Some(AssignOp::Rem),
                TokenKind::CaretEq => Some(AssignOp::Pow),
                _ => None,
            };
            let Some(op) = op else {
                return Ok(left);
            };
            self.advance();
            let Expr::Variable(name) = left else {
                return Err(ExpressionError::parse(
                    "assignment target must be a variable",
                    self.current().start,
                ));
            };
            let value = self.parse_assignment()?;
            self.node(Expr::Assign(name, op, Box::new(value)))
        })();
        self.leave();
        result
    }

    fn parse_ternary(&mut self) -> Result<Expr, ExpressionError> {
        let condition = self.parse_or()?;
        if !self.eat(&TokenKind::Question) {
            return Ok(condition);
        }
        let then_branch = self.parse_assignment()?;
        self.expect(&TokenKind::Colon)?;
        let else_branch = self.parse_assignment()?;
        self.node(Expr::Ternary(
            Box::new(condition),
            Box::new(then_branch),
            Box::new(else_branch),
        ))
    }

    fn parse_or(&mut self) -> Result<Expr, ExpressionError> {
        let mut left = self.parse_and()?;
        while self.eat(&TokenKind::OrOr) {
            let right = self.parse_and()?;
            left = self.node(Expr::Binary(BinOp::Or, Box::new(left), Box::new(right)))?;
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, ExpressionError> {
        let mut left = self.parse_equality()?;
        while self.eat(&TokenKind::AndAnd) {
            let right = self.parse_equality()?;
            left = self.node(Expr::Binary(BinOp::And, Box::new(left), Box::new(right)))?;
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, ExpressionError> {
        let mut left = self.parse_comparison()?;
        loop {
            let op = match self.current_kind() {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::BangEq => BinOp::Ne,
                _ => break,
            };
            self.advance();
            let right = self.parse_comparison()?;
            left = self.node(Expr::Binary(op, Box::new(left), Box::new(right)))?;
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, ExpressionError> {
        let mut left = self.parse_additive()?;
        loop {
            let op = match self.current_kind() {
                TokenKind::Less => BinOp::Lt,
                TokenKind::LessEq => BinOp::Le,
                TokenKind::Greater => BinOp::Gt,
                TokenKind::GreaterEq => BinOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.parse_additive()?;
            left = self.node(Expr::Binary(op, Box::new(left), Box::new(right)))?;
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, ExpressionError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.current_kind() {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_multiplicative()?;
            left = self.node(Expr::Binary(op, Box::new(left), Box::new(right)))?;
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, ExpressionError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.current_kind() {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Rem,
                _ => break,
            };
            self.advance();
            let right = self.parse_unary()?;
            left = self.node(Expr::Binary(op, Box::new(left), Box::new(right)))?;
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, ExpressionError> {
        self.enter()?;
        let result = match self.current_kind() {
            TokenKind::Minus => {
                self.advance();
                let operand = self.parse_unary()?;
                self.node(Expr::Unary(UnOp::Neg, Box::new(operand)))
            }
            TokenKind::Plus => {
                self.advance();
                let operand = self.parse_unary()?;
                self.node(Expr::Unary(UnOp::Plus, Box::new(operand)))
            }
            TokenKind::Bang => {
                self.advance();
                let operand = self.parse_unary()?;
                self.node(Expr::Unary(UnOp::Not, Box::new(operand)))
            }
            TokenKind::PlusPlus => {
                self.advance();
                let name = self.expect_variable()?;
                self.node(Expr::IncDec {
                    name,
                    delta: 1.0,
                    postfix: false,
                })
            }
            TokenKind::MinusMinus => {
                self.advance();
                let name = self.expect_variable()?;
                self.node(Expr::IncDec {
                    name,
                    delta: -1.0,
                    postfix: false,
                })
            }
            _ => self.parse_power(),
        };
        self.leave();
        result
    }

    fn parse_power(&mut self) -> Result<Expr, ExpressionError> {
        let left = self.parse_postfix()?;
        if self.eat(&TokenKind::Caret) {
            let right = self.parse_unary()?;
            return self.node(Expr::Binary(BinOp::Pow, Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn parse_postfix(&mut self) -> Result<Expr, ExpressionError> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.current_kind() {
                TokenKind::Bang => {
                    self.advance();
                    expr = self.node(Expr::Factorial(Box::new(expr)))?;
                }
                TokenKind::PlusPlus | TokenKind::MinusMinus => {
                    let delta = if matches!(self.current_kind(), TokenKind::PlusPlus) {
                        1.0
                    } else {
                        -1.0
                    };
                    self.advance();
                    let Expr::Variable(name) = expr else {
                        return Err(ExpressionError::parse(
                            "increment/decrement target must be a variable",
                            self.current().start,
                        ));
                    };
                    expr = self.node(Expr::IncDec {
                        name,
                        delta,
                        postfix: true,
                    })?;
                }
                _ => return Ok(expr),
            }
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, ExpressionError> {
        let token = self.advance();
        match token.kind {
            TokenKind::Number(value) => self.node(Expr::Number(value)),
            TokenKind::String(value) => self.node(Expr::String(value)),
            TokenKind::True => self.node(Expr::Bool(true)),
            TokenKind::False => self.node(Expr::Bool(false)),
            TokenKind::Ident(name) => {
                if !self.eat(&TokenKind::LParen) {
                    return self.node(Expr::Variable(name));
                }
                if !is_builtin_function(&name) {
                    return Err(ExpressionError::UnknownFunction(name));
                }
                let mut args = Vec::new();
                if !self.eat(&TokenKind::RParen) {
                    loop {
                        args.push(self.parse_assignment()?);
                        if self.eat(&TokenKind::Comma) {
                            continue;
                        }
                        self.expect(&TokenKind::RParen)?;
                        break;
                    }
                }
                self.node(Expr::Call(name, args))
            }
            TokenKind::LParen => {
                if self.eat(&TokenKind::RParen) {
                    return Err(ExpressionError::parse("empty parentheses", token.start));
                }
                let inner = self.parse_sequence()?;
                self.expect(&TokenKind::RParen)?;
                Ok(inner)
            }
            TokenKind::Eof => Err(ExpressionError::parse(
                "unexpected end of expression",
                token.start,
            )),
            other => Err(ExpressionError::parse(
                format!("unexpected token {other:?}"),
                token.start,
            )),
        }
    }

    fn expect_variable(&mut self) -> Result<String, ExpressionError> {
        let token = self.advance();
        if let TokenKind::Ident(name) = token.kind {
            Ok(name)
        } else {
            Err(ExpressionError::parse(
                "expected a variable name",
                token.start,
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// Evaluator
// ---------------------------------------------------------------------------

struct Evaluator<'a> {
    context: &'a mut EvalContext,
    steps: u64,
    depth: usize,
}

impl Evaluator<'_> {
    fn tick(&mut self) -> Result<(), ExpressionError> {
        self.steps += 1;
        if self.steps > self.context.max_steps {
            return Err(ExpressionError::StepLimit {
                limit: self.context.max_steps,
            });
        }
        if (self.steps == 1 || self.steps.is_multiple_of(1024))
            && let Some(deadline) = self.context.deadline
            && Instant::now() >= deadline
        {
            return Err(ExpressionError::DeadlineExceeded);
        }
        Ok(())
    }

    fn check_output(&self, value: &Value) -> Result<(), ExpressionError> {
        if let Value::String(text) = value
            && text.len() > self.context.max_output_len
        {
            return Err(ExpressionError::OutputLimit {
                limit: self.context.max_output_len,
            });
        }
        Ok(())
    }

    fn eval(&mut self, expr: &Expr) -> Result<Value, ExpressionError> {
        self.tick()?;
        self.depth += 1;
        if self.depth > self.context.max_depth {
            self.depth -= 1;
            return Err(ExpressionError::DepthLimit {
                limit: self.context.max_depth,
            });
        }
        let result = self.eval_inner(expr);
        self.depth -= 1;
        if let Ok(value) = &result {
            self.check_output(value)?;
        }
        result
    }

    fn eval_inner(&mut self, expr: &Expr) -> Result<Value, ExpressionError> {
        match expr {
            Expr::Number(value) => Ok(Value::Number(*value)),
            Expr::String(value) => {
                let value = Value::String(value.clone());
                self.check_output(&value)?;
                Ok(value)
            }
            Expr::Bool(value) => Ok(Value::Bool(*value)),
            Expr::Variable(name) => self
                .context
                .variables
                .get(name)
                .cloned()
                .or_else(|| constant(name))
                .ok_or_else(|| ExpressionError::UnknownVariable(name.clone())),
            Expr::Unary(op, operand) => {
                let value = self.eval(operand)?;
                apply_unary(*op, value)
            }
            Expr::Binary(BinOp::And, left, right) => {
                if !self.eval(left)?.as_bool() {
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(self.eval(right)?.as_bool()))
            }
            Expr::Binary(BinOp::Or, left, right) => {
                if self.eval(left)?.as_bool() {
                    return Ok(Value::Bool(true));
                }
                Ok(Value::Bool(self.eval(right)?.as_bool()))
            }
            Expr::Binary(op, left, right) => {
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                apply_binary(*op, left, right)
            }
            Expr::Ternary(condition, then_branch, else_branch) => {
                if self.eval(condition)?.as_bool() {
                    self.eval(then_branch)
                } else {
                    self.eval(else_branch)
                }
            }
            Expr::Assign(name, op, value) => {
                let value = self.eval(value)?;
                let result = match op {
                    AssignOp::Set => value,
                    AssignOp::Add => {
                        let current = self.lookup(name)?;
                        apply_binary(BinOp::Add, current, value)?
                    }
                    AssignOp::Sub => {
                        let current = self.lookup(name)?;
                        apply_binary(BinOp::Sub, current, value)?
                    }
                    AssignOp::Mul => {
                        let current = self.lookup(name)?;
                        apply_binary(BinOp::Mul, current, value)?
                    }
                    AssignOp::Div => {
                        let current = self.lookup(name)?;
                        apply_binary(BinOp::Div, current, value)?
                    }
                    AssignOp::Rem => {
                        let current = self.lookup(name)?;
                        apply_binary(BinOp::Rem, current, value)?
                    }
                    AssignOp::Pow => {
                        let current = self.lookup(name)?;
                        apply_binary(BinOp::Pow, current, value)?
                    }
                };
                self.context.variables.insert(name.clone(), result.clone());
                Ok(result)
            }
            Expr::IncDec {
                name,
                delta,
                postfix,
            } => {
                let current = self.lookup(name)?;
                let number = current.as_number()?;
                let updated = Value::Number(number + delta);
                self.context.variables.insert(name.clone(), updated.clone());
                Ok(if *postfix {
                    Value::Number(number)
                } else {
                    updated
                })
            }
            Expr::Factorial(operand) => {
                let number = self.eval(operand)?.as_number()?;
                Ok(Value::Number(factorial(number)?))
            }
            Expr::Call(name, args) => self.eval_call(name, args),
            Expr::Sequence(items) => {
                let mut last = Value::Number(0.0);
                for item in items {
                    last = self.eval(item)?;
                }
                Ok(last)
            }
        }
    }

    fn lookup(&self, name: &str) -> Result<Value, ExpressionError> {
        self.context
            .variables
            .get(name)
            .cloned()
            .ok_or_else(|| ExpressionError::UnknownVariable(name.to_owned()))
    }

    fn eval_call(&mut self, name: &str, args: &[Expr]) -> Result<Value, ExpressionError> {
        if name == "if" {
            if args.len() != 3 {
                return Err(ExpressionError::TypeError(format!(
                    "if expects 3 arguments, found {}",
                    args.len()
                )));
            }
            return if self.eval(&args[0])?.as_bool() {
                self.eval(&args[1])
            } else {
                self.eval(&args[2])
            };
        }
        if name == "random" {
            expect_arity(name, args, 0, 0)?;
            return Ok(Value::Number(self.context.next_random()));
        }
        if name == "randint" {
            expect_arity(name, args, 1, 1)?;
            let bound = self.eval(&args[0])?.as_number()?;
            if !bound.is_finite() || bound <= 0.0 {
                return Ok(Value::Number(0.0));
            }
            let bound = bound.floor().min(f64::from(u32::MAX)) as u32;
            return Ok(Value::Number(f64::from(self.context.next_randint(bound))));
        }
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg)?);
        }
        let value = call_builtin(name, &values)?;
        self.check_output(&value)?;
        Ok(value)
    }
}

fn expect_arity(name: &str, args: &[Expr], min: usize, max: usize) -> Result<(), ExpressionError> {
    let count = args.len();
    if count < min || count > max {
        let expected = if min == max {
            format!("{min}")
        } else {
            format!("{min}..={max}")
        };
        return Err(ExpressionError::TypeError(format!(
            "{name} expects {expected} arguments, found {count}"
        )));
    }
    Ok(())
}

fn apply_unary(op: UnOp, value: Value) -> Result<Value, ExpressionError> {
    match op {
        UnOp::Not => Ok(Value::Bool(!value.as_bool())),
        UnOp::Plus => Ok(Value::Number(value.as_number()?)),
        UnOp::Neg => match value {
            Value::Vector3(vector) => Ok(Value::Vector3(-vector)),
            other => Ok(Value::Number(-other.as_number()?)),
        },
    }
}

fn apply_binary(op: BinOp, left: Value, right: Value) -> Result<Value, ExpressionError> {
    match op {
        BinOp::Add => add_values(left, right),
        BinOp::Sub => map_numeric2(left, right, "subtract", |a, b| Ok(a - b)),
        BinOp::Mul => map_numeric2(left, right, "multiply", |a, b| Ok(a * b)),
        BinOp::Div => map_numeric2(left, right, "divide", |a, b| {
            if b == 0.0 {
                Err(ExpressionError::DivisionByZero)
            } else {
                Ok(a / b)
            }
        }),
        BinOp::Rem => map_numeric2(left, right, "remainder", |a, b| {
            if b == 0.0 {
                Err(ExpressionError::DivisionByZero)
            } else {
                Ok(a % b)
            }
        }),
        BinOp::Pow => map_numeric2(left, right, "power", |a, b| {
            Ok(sunrise_core::jmath::pow(a, b))
        }),
        BinOp::Lt => compare_values(left, right, |ordering| ordering.is_lt()),
        BinOp::Le => compare_values(left, right, |ordering| ordering.is_le()),
        BinOp::Gt => compare_values(left, right, |ordering| ordering.is_gt()),
        BinOp::Ge => compare_values(left, right, |ordering| ordering.is_ge()),
        BinOp::Eq | BinOp::Ne => {
            let equal = values_equal(&left, &right)?;
            Ok(Value::Bool(if matches!(op, BinOp::Eq) {
                equal
            } else {
                !equal
            }))
        }
        BinOp::And | BinOp::Or => Err(ExpressionError::TypeError(
            "logical operator evaluated without short-circuiting".to_owned(),
        )),
    }
}

fn add_values(left: Value, right: Value) -> Result<Value, ExpressionError> {
    match (left, right) {
        (Value::String(a), Value::String(b)) => Ok(Value::String(a + &b)),
        (Value::String(a), b) => Ok(Value::String(a + &b.to_string())),
        (a, Value::String(b)) => Ok(Value::String(a.to_string() + &b)),
        (a, b) => map_numeric2(a, b, "add", |x, y| Ok(x + y)),
    }
}

/// Apply a scalar operation to two numeric or vector operands. Scalars coerce
/// booleans; a vector with a scalar applies component-wise, and two vectors
/// apply component-wise.
fn map_numeric2<F>(
    left: Value,
    right: Value,
    operation: &str,
    apply: F,
) -> Result<Value, ExpressionError>
where
    F: Fn(f64, f64) -> Result<f64, ExpressionError>,
{
    let vector_result = match (&left, &right) {
        (Value::Vector3(a), Value::Vector3(b)) => Some((*a, *b)),
        (Value::Vector3(a), b) => Some((*a, DVec3::splat(b.as_number()?))),
        (a, Value::Vector3(b)) => Some((DVec3::splat(a.as_number()?), *b)),
        _ => None,
    };
    if let Some((a, b)) = vector_result {
        return Ok(Value::Vector3(DVec3::new(
            apply(a.x, b.x)?,
            apply(a.y, b.y)?,
            apply(a.z, b.z)?,
        )));
    }
    let a = left
        .as_number()
        .map_err(|_| ExpressionError::TypeError(format!("cannot {operation} these values")))?;
    let b = right
        .as_number()
        .map_err(|_| ExpressionError::TypeError(format!("cannot {operation} these values")))?;
    Ok(Value::Number(apply(a, b)?))
}

fn compare_values<F>(left: Value, right: Value, accept: F) -> Result<Value, ExpressionError>
where
    F: Fn(std::cmp::Ordering) -> bool,
{
    let ordering = match (&left, &right) {
        (Value::String(a), Value::String(b)) => a.cmp(b),
        (Value::Vector3(_), _)
        | (_, Value::Vector3(_))
        | (Value::String(_), _)
        | (_, Value::String(_)) => {
            return Err(ExpressionError::TypeError(
                "cannot order these values".to_owned(),
            ));
        }
        _ => left
            .as_number()?
            .partial_cmp(&right.as_number()?)
            .ok_or_else(|| ExpressionError::TypeError("cannot compare NaN values".to_owned()))?,
    };
    Ok(Value::Bool(accept(ordering)))
}

fn values_equal(left: &Value, right: &Value) -> Result<bool, ExpressionError> {
    Ok(match (left, right) {
        (Value::Number(a), Value::Number(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Vector3(a), Value::Vector3(b)) => a == b,
        (Value::Number(a), Value::Bool(b)) | (Value::Bool(b), Value::Number(a)) => {
            *a == if *b { 1.0 } else { 0.0 }
        }
        _ => {
            return Err(ExpressionError::TypeError(
                "cannot compare values of different types".to_owned(),
            ));
        }
    })
}

fn factorial(value: f64) -> Result<f64, ExpressionError> {
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 {
        return Err(ExpressionError::TypeError(
            "factorial needs a non-negative integer".to_owned(),
        ));
    }
    if value > 170.0 {
        return Ok(f64::INFINITY);
    }
    let mut result = 1.0;
    let mut factor = 2.0;
    while factor <= value {
        result *= factor;
        factor += 1.0;
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// Built-in functions
// ---------------------------------------------------------------------------

fn is_builtin_function(name: &str) -> bool {
    matches!(
        name,
        "abs"
            | "sqrt"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "atan2"
            | "floor"
            | "ceil"
            | "round"
            | "rint"
            | "min"
            | "max"
            | "clamp"
            | "lerp"
            | "pow"
            | "log"
            | "ln"
            | "log10"
            | "exp"
            | "cbrt"
            | "sign"
            | "random"
            | "randint"
            | "hypot"
            | "length"
            | "normalize"
            | "vec3"
            | "vec"
            | "vector"
            | "dot"
            | "cross"
            | "if"
    )
}

fn call_builtin(name: &str, args: &[Value]) -> Result<Value, ExpressionError> {
    match name {
        "abs" => unary_numeric(name, args, f64::abs),
        "sqrt" => unary_numeric(name, args, f64::sqrt),
        "sin" => unary_numeric(name, args, sunrise_core::jmath::sin),
        "cos" => unary_numeric(name, args, sunrise_core::jmath::cos),
        "tan" => unary_numeric(name, args, sunrise_core::jmath::tan),
        "asin" => unary_numeric(name, args, sunrise_core::jmath::asin),
        "acos" => unary_numeric(name, args, sunrise_core::jmath::acos),
        "atan" => unary_numeric(name, args, sunrise_core::jmath::atan),
        "floor" => unary_numeric(name, args, f64::floor),
        "ceil" => unary_numeric(name, args, f64::ceil),
        "round" => unary_numeric(name, args, |value| sunrise_core::jmath::round(value) as f64),
        "rint" => unary_numeric(name, args, f64::round_ties_even),
        "log" | "ln" => unary_numeric(name, args, sunrise_core::jmath::log),
        "log10" => unary_numeric(name, args, sunrise_core::jmath::log10),
        "exp" => unary_numeric(name, args, sunrise_core::jmath::exp),
        "cbrt" => unary_numeric(name, args, sunrise_core::jmath::cbrt),
        "sign" => unary_numeric(name, args, java_signum),
        "atan2" => {
            expect_count(name, args, 2)?;
            Ok(Value::Number(sunrise_core::jmath::atan2(
                args[0].as_number()?,
                args[1].as_number()?,
            )))
        }
        "pow" => {
            expect_count(name, args, 2)?;
            apply_binary(BinOp::Pow, args[0].clone(), args[1].clone())
        }
        "min" | "max" => {
            expect_range(name, args, 2, usize::MAX)?;
            let mut iter = args.iter();
            let first = iter.next().expect("at least two arguments");
            let mut result = first.clone();
            for value in iter {
                result = if name == "min" {
                    min_values(result, value.clone())?
                } else {
                    max_values(result, value.clone())?
                };
            }
            Ok(result)
        }
        "clamp" => {
            expect_count(name, args, 3)?;
            clamp_values(&args[0], &args[1], &args[2])
        }
        "lerp" => {
            expect_count(name, args, 3)?;
            let t = args[2].as_number()?;
            lerp_values(&args[0], &args[1], t)
        }
        "hypot" => {
            expect_range(name, args, 2, usize::MAX)?;
            let mut sum = 0.0;
            for value in args {
                let value = value.as_number()?;
                sum += value * value;
            }
            Ok(Value::Number(sum.sqrt()))
        }
        "length" => {
            expect_count(name, args, 1)?;
            match &args[0] {
                Value::Vector3(vector) => Ok(Value::Number(vector.length())),
                value => Ok(Value::Number(value.as_number()?.abs())),
            }
        }
        "normalize" => {
            expect_count(name, args, 1)?;
            let vector = args[0].as_vector3()?;
            let length = vector.length();
            Ok(Value::Vector3(if length == 0.0 {
                DVec3::ZERO
            } else {
                vector / length
            }))
        }
        "vec3" | "vec" | "vector" => {
            expect_count(name, args, 3)?;
            Ok(Value::Vector3(DVec3::new(
                args[0].as_number()?,
                args[1].as_number()?,
                args[2].as_number()?,
            )))
        }
        "dot" => {
            expect_count(name, args, 2)?;
            Ok(Value::Number(
                args[0].as_vector3()?.dot(args[1].as_vector3()?),
            ))
        }
        "cross" => {
            expect_count(name, args, 2)?;
            Ok(Value::Vector3(
                args[0].as_vector3()?.cross(args[1].as_vector3()?),
            ))
        }
        "if" | "random" | "randint" => Err(ExpressionError::TypeError(format!(
            "{name} is evaluated lazily and cannot be called here"
        ))),
        other => Err(ExpressionError::UnknownFunction(other.to_owned())),
    }
}

fn expect_count(name: &str, args: &[Value], count: usize) -> Result<(), ExpressionError> {
    if args.len() == count {
        Ok(())
    } else {
        Err(ExpressionError::TypeError(format!(
            "{name} expects {count} arguments, found {}",
            args.len()
        )))
    }
}

fn expect_range(name: &str, args: &[Value], min: usize, max: usize) -> Result<(), ExpressionError> {
    if args.len() >= min && args.len() <= max {
        Ok(())
    } else {
        Err(ExpressionError::TypeError(format!(
            "{name} expects {min}..={max} arguments, found {}",
            args.len()
        )))
    }
}

/// Apply a scalar function to a number or every component of a vector.
fn unary_numeric(
    name: &str,
    args: &[Value],
    apply: impl Fn(f64) -> f64,
) -> Result<Value, ExpressionError> {
    expect_count(name, args, 1)?;
    match &args[0] {
        Value::Vector3(vector) => Ok(Value::Vector3(DVec3::new(
            apply(vector.x),
            apply(vector.y),
            apply(vector.z),
        ))),
        value => Ok(Value::Number(apply(value.as_number()?))),
    }
}

fn min_values(left: Value, right: Value) -> Result<Value, ExpressionError> {
    map_numeric2(left, right, "compare", |a, b| Ok(java_min(a, b)))
}

fn max_values(left: Value, right: Value) -> Result<Value, ExpressionError> {
    map_numeric2(left, right, "compare", |a, b| Ok(java_max(a, b)))
}

/// `Math.min` semantics: NaN propagates and `-0.0` wins over `+0.0`.
fn java_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// `Math.max` semantics: NaN propagates and `+0.0` wins over `-0.0`.
fn java_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_positive() { a } else { b }
    } else if a > b {
        a
    } else {
        b
    }
}

/// `Math.signum` semantics: zero (including signed zero) stays zero, NaN stays
/// NaN.
fn java_signum(value: f64) -> f64 {
    if value.is_nan() {
        f64::NAN
    } else if value == 0.0 {
        0.0
    } else if value > 0.0 {
        1.0
    } else {
        -1.0
    }
}

fn clamp_values(value: &Value, low: &Value, high: &Value) -> Result<Value, ExpressionError> {
    match value {
        Value::Vector3(vector) => {
            let low = low.as_number()?;
            let high = high.as_number()?;
            if low > high {
                return Err(ExpressionError::TypeError(
                    "clamp lower bound exceeds upper bound".to_owned(),
                ));
            }
            Ok(Value::Vector3(DVec3::new(
                vector.x.clamp(low, high),
                vector.y.clamp(low, high),
                vector.z.clamp(low, high),
            )))
        }
        value => {
            let low = low.as_number()?;
            let high = high.as_number()?;
            if low > high {
                return Err(ExpressionError::TypeError(
                    "clamp lower bound exceeds upper bound".to_owned(),
                ));
            }
            Ok(Value::Number(value.as_number()?.clamp(low, high)))
        }
    }
}

fn lerp_values(left: &Value, right: &Value, t: f64) -> Result<Value, ExpressionError> {
    match (left, right) {
        (Value::Vector3(a), Value::Vector3(b)) => Ok(Value::Vector3(*a + (*b - *a) * t)),
        (Value::Vector3(a), b) => {
            let b = b.as_number()?;
            Ok(Value::Vector3(*a + (DVec3::splat(b) - *a) * t))
        }
        (a, Value::Vector3(b)) => {
            let a = a.as_number()?;
            Ok(Value::Vector3(DVec3::splat(a) + (*b - DVec3::splat(a)) * t))
        }
        (a, b) => {
            let a = a.as_number()?;
            let b = b.as_number()?;
            Ok(Value::Number(a + (b - a) * t))
        }
    }
}
