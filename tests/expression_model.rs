//! Behavioural tests for the in-tree WorldEdit expression engine.

use std::time::{Duration, Instant};

use glam::DVec3;
use sunrise_worldedit::model::expression::{
    EvalContext, Expression, ExpressionError, Value, eval_str,
};

fn number(source: &str) -> f64 {
    match eval_str(source).unwrap_or_else(|error| panic!("{source:?} failed: {error}")) {
        Value::Number(value) => value,
        other => panic!("{source:?} produced {other:?}, expected a number"),
    }
}

fn boolean(source: &str) -> bool {
    match eval_str(source).unwrap_or_else(|error| panic!("{source:?} failed: {error}")) {
        Value::Bool(value) => value,
        other => panic!("{source:?} produced {other:?}, expected a bool"),
    }
}

fn vector(source: &str) -> DVec3 {
    match eval_str(source).unwrap_or_else(|error| panic!("{source:?} failed: {error}")) {
        Value::Vector3(value) => value,
        other => panic!("{source:?} produced {other:?}, expected a vector"),
    }
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-12,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn parses_literals() {
    assert_eq!(number("42"), 42.0);
    assert_eq!(number(".5"), 0.5);
    assert_eq!(number("1.5e2"), 150.0);
    assert_eq!(number("1.5E-2"), 0.015);
    assert_eq!(eval_str("true").unwrap(), Value::Bool(true));
    assert_eq!(eval_str("false").unwrap(), Value::Bool(false));
    assert_eq!(
        eval_str(r#""hello world""#).unwrap(),
        Value::String("hello world".to_owned())
    );
    assert_eq!(
        eval_str(r#""a\n\tb""#).unwrap(),
        Value::String("a\n\tb".to_owned())
    );
    assert_close(number("pi"), std::f64::consts::PI);
    assert_close(number("e"), std::f64::consts::E);
}

#[test]
fn honours_precedence_and_associativity() {
    assert_eq!(number("2+3*4"), 14.0);
    assert_eq!(number("(2+3)*4"), 20.0);
    assert_eq!(number("10-3-2"), 5.0);
    assert_eq!(number("8/4/2"), 1.0);
    assert_eq!(number("1+2*3^2"), 19.0);
    // Power is right-associative and binds tighter than unary minus.
    assert_eq!(number("2^3^2"), 512.0);
    assert_eq!(number("-2^2"), -4.0);
    assert_eq!(number("2^-2"), 0.25);
    assert_eq!(number("1+2!"), 3.0);
    assert_eq!(number("5!"), 120.0);
    assert_eq!(number("2^3!"), 64.0);
}

#[test]
fn evaluates_comparisons_and_logic() {
    assert!(boolean("1 < 2"));
    assert!(boolean("2 <= 2"));
    assert!(boolean("3 > 2"));
    assert!(!boolean("3 >= 4"));
    assert!(boolean("1 == 1"));
    assert!(boolean("1 == true"));
    assert!(boolean("1 != 2"));
    assert!(boolean("1 && 2"));
    assert!(!boolean("1 && 0"));
    assert!(boolean("0 || 3"));
    assert!(boolean("!0"));
    assert!(!boolean("!5"));
    assert!(boolean("true && true"));
}

#[test]
fn short_circuits_logical_operators() {
    // The right operand never runs, so the division by zero is unreachable.
    assert!(!boolean("0 && (1/0)"));
    assert!(boolean("1 || (1/0)"));
    let mut context = EvalContext::new();
    let expression = Expression::parse("a = 0, 0 && (a = 1), a").unwrap();
    assert_eq!(expression.eval(&mut context).unwrap(), Value::Number(0.0));
    let expression = Expression::parse("a = 0, 1 || (a = 1), a").unwrap();
    assert_eq!(expression.eval(&mut context).unwrap(), Value::Number(0.0));
}

#[test]
fn evaluates_ternary() {
    assert_eq!(number("1 ? 2 : 3"), 2.0);
    assert_eq!(number("0 ? 2 : 3"), 3.0);
    assert_eq!(number("0 ? 1 : 1 ? 2 : 3"), 2.0);
    assert_eq!(number("1 ? 0 ? 4 : 5 : 6"), 5.0);
    // Only the chosen branch is evaluated.
    assert_eq!(number("1 ? 5 : 1/0"), 5.0);
    assert_eq!(number("if(0, 1/0, 3)"), 3.0);
    assert_eq!(number("if(1, 4, 1/0)"), 4.0);
}

#[test]
fn evaluates_math_functions() {
    assert_eq!(number("abs(-3)"), 3.0);
    assert_eq!(number("sqrt(9)"), 3.0);
    assert_eq!(number("floor(2.9)"), 2.0);
    assert_eq!(number("ceil(2.1)"), 3.0);
    assert_eq!(number("round(2.5)"), 3.0);
    assert_eq!(number("round(-2.5)"), -2.0);
    assert_eq!(number("min(4, 2, 9)"), 2.0);
    assert_eq!(number("max(4, 2, 9)"), 9.0);
    assert_eq!(number("clamp(12, 0, 10)"), 10.0);
    assert_eq!(number("clamp(-2, 0, 10)"), 0.0);
    assert_eq!(number("lerp(2, 4, 0.5)"), 3.0);
    assert_eq!(number("pow(2, 10)"), 1024.0);
    assert_eq!(number("sign(-5)"), -1.0);
    assert_eq!(number("sign(0)"), 0.0);
    assert_eq!(number("length(-3)"), 3.0);
    assert_eq!(number("hypot(3, 4)"), 5.0);
    assert_close(number("sin(0)"), 0.0);
    assert_close(number("cos(0)"), 1.0);
    assert_close(number("atan2(1, 1)"), std::f64::consts::FRAC_PI_4);
    assert_close(number("log(exp(1))"), 1.0);
    assert_close(number("log10(1000)"), 3.0);
    assert_close(number("cbrt(27)"), 3.0);
    // Vector-aware math.
    assert_eq!(vector("abs(vec3(-1, 2, -3))"), DVec3::new(1.0, 2.0, 3.0));
}

#[test]
fn supports_variables_assignment_and_updates() {
    assert_eq!(number("a = 2, b = a * 3, a + b"), 8.0);
    assert_eq!(number("a = 5, a += 2, a *= 3, a"), 21.0);
    assert_eq!(number("a = 2 ^ 3, a %= 5, a"), 3.0);
    // Assignment is an expression and right-associative.
    assert_eq!(number("a = b = 3"), 3.0);
    assert_eq!(number("a = 1, a = b = a + 1, b"), 2.0);
    assert_eq!(number("a = 1, a++"), 1.0);
    assert_eq!(number("a = 1, a++, a"), 2.0);
    assert_eq!(number("a = 1, ++a"), 2.0);
    assert_eq!(number("a = 1, a--, a"), 0.0);
    assert_eq!(number("a = 1, --a"), 0.0);
}

#[test]
fn reads_context_variables() {
    let mut context = EvalContext::new().with_variable("radius", 3.0);
    context.set_variable("name", "sunrise");
    let expression = Expression::parse("radius * 2").unwrap();
    assert_eq!(expression.eval(&mut context).unwrap(), Value::Number(6.0));
    assert_eq!(
        context.get_variable("name"),
        Some(&Value::String("sunrise".to_owned()))
    );
    context.set_xyz(1.0, 2.0, 3.0);
    let expression = Expression::parse("x + y * z").unwrap();
    assert_eq!(expression.eval(&mut context).unwrap(), Value::Number(7.0));
}

#[test]
fn evaluates_worldedit_style_expressions() {
    let mut context = EvalContext::new();
    let predicate = Expression::parse("x*x + z*z < 10").unwrap();
    context.set_xyz(1.0, 0.0, 2.0);
    assert_eq!(predicate.eval(&mut context).unwrap(), Value::Bool(true));
    context.set_xyz(3.0, 0.0, 3.0);
    assert_eq!(predicate.eval(&mut context).unwrap(), Value::Bool(false));

    let wave = Expression::parse("sin(x/3)*2").unwrap();
    context.set_xyz(0.0, 0.0, 0.0);
    assert_eq!(wave.eval(&mut context).unwrap(), Value::Number(0.0));

    let lattice = Expression::parse("(x + y + z) % 3 == 0").unwrap();
    context.set_xyz(1.0, 1.0, 1.0);
    assert_eq!(lattice.eval(&mut context).unwrap(), Value::Bool(true));
    context.set_xyz(1.0, 1.0, 2.0);
    assert_eq!(lattice.eval(&mut context).unwrap(), Value::Bool(false));
}

#[test]
fn evaluates_vectors() {
    assert_eq!(
        vector("vec3(1, 2, 3) + vec3(2, 3, 4)"),
        DVec3::new(3.0, 5.0, 7.0)
    );
    assert_eq!(vector("vec3(1, 2, 3) * 2"), DVec3::new(2.0, 4.0, 6.0));
    assert_eq!(vector("2 * vec3(1, 2, 3)"), DVec3::new(2.0, 4.0, 6.0));
    assert_eq!(vector("vec3(2, 4, 6) / 2"), DVec3::new(1.0, 2.0, 3.0));
    assert_eq!(number("length(vec3(3, 4, 0))"), 5.0);
    assert_eq!(
        vector("normalize(vec3(0, 5, 0))"),
        DVec3::new(0.0, 1.0, 0.0)
    );
    assert_eq!(number("dot(vec3(1, 2, 3), vec3(4, 5, 6))"), 32.0);
    assert_eq!(
        vector("cross(vec3(1, 0, 0), vec3(0, 1, 0))"),
        DVec3::new(0.0, 0.0, 1.0)
    );
    assert!(boolean("vec3(1, 2, 3) == vec3(1, 2, 3)"));
    assert!(boolean("vec3(1, 2, 3) != vec3(1, 2, 4)"));
    assert_eq!(
        vector("lerp(vec3(0, 0, 0), vec3(2, 4, 6), 0.5)"),
        DVec3::new(1.0, 2.0, 3.0)
    );
}

#[test]
fn concatenates_strings_and_enforces_output_limit() {
    assert_eq!(
        eval_str(r#""a" + "b""#).unwrap(),
        Value::String("ab".to_owned())
    );
    assert_eq!(
        eval_str(r#""value=" + 3"#).unwrap(),
        Value::String("value=3".to_owned())
    );
    let mut context = EvalContext::new();
    context.set_max_output_len(1);
    let expression = Expression::parse(r#""a" + "b""#).unwrap();
    assert_eq!(
        expression.eval(&mut context).unwrap_err(),
        ExpressionError::OutputLimit { limit: 1 }
    );
}

#[test]
fn reports_typed_errors() {
    assert!(matches!(
        Expression::parse("2 +"),
        Err(ExpressionError::Parse { .. })
    ));
    assert!(matches!(
        Expression::parse(""),
        Err(ExpressionError::Parse { .. })
    ));
    assert!(matches!(
        Expression::parse("(1 + 2"),
        Err(ExpressionError::Parse { .. })
    ));
    assert_eq!(
        Expression::parse("(1 + 2").unwrap_err(),
        ExpressionError::Parse {
            message: "expected RParen, found Eof".to_owned(),
            position: 6,
        }
    );
    assert_eq!(
        eval_str("missing + 1").unwrap_err(),
        ExpressionError::UnknownVariable("missing".to_owned())
    );
    assert_eq!(
        Expression::parse("nope(1)").unwrap_err(),
        ExpressionError::UnknownFunction("nope".to_owned())
    );
    assert_eq!(
        eval_str("1 / 0").unwrap_err(),
        ExpressionError::DivisionByZero
    );
    assert_eq!(
        eval_str("1 % 0").unwrap_err(),
        ExpressionError::DivisionByZero
    );
    assert!(matches!(
        eval_str(r#""a" - 1"#).unwrap_err(),
        ExpressionError::TypeError(_)
    ));
    assert!(matches!(
        eval_str("5!").unwrap(),
        Value::Number(value) if value == 120.0
    ));
    assert!(matches!(
        eval_str("(-1)!"),
        Err(ExpressionError::TypeError(_))
    ));
}

#[test]
fn enforces_step_limit() {
    let mut context = EvalContext::new();
    context.set_max_steps(3);
    let expression = Expression::parse("1 + 2 + 3").unwrap();
    assert_eq!(
        expression.eval(&mut context).unwrap_err(),
        ExpressionError::StepLimit { limit: 3 }
    );

    // A fresh eval resets the step counter, so a wide budget still works.
    context.set_max_steps(100);
    assert_eq!(expression.eval(&mut context).unwrap(), Value::Number(6.0));
}

#[test]
fn enforces_depth_limit() {
    let mut context = EvalContext::new();
    context.set_max_depth(1);
    let expression = Expression::parse("1 + 2").unwrap();
    assert_eq!(
        expression.eval(&mut context).unwrap_err(),
        ExpressionError::DepthLimit { limit: 1 }
    );
}

#[test]
fn enforces_deadline() {
    let mut context = EvalContext::new();
    context.set_deadline(Some(Instant::now() - Duration::from_millis(1)));
    let expression = Expression::parse("1 + 1").unwrap();
    assert_eq!(
        expression.eval(&mut context).unwrap_err(),
        ExpressionError::DeadlineExceeded
    );
}

#[test]
fn random_is_deterministic_and_bounded() {
    let expression = Expression::parse("random()").unwrap();
    let mut first = EvalContext::with_seed(1234);
    let mut second = EvalContext::with_seed(1234);
    let a = expression.eval(&mut first).unwrap().as_number().unwrap();
    let b = expression.eval(&mut second).unwrap().as_number().unwrap();
    let c = expression.eval(&mut first).unwrap().as_number().unwrap();
    assert_eq!(a, b, "same seed must produce the same stream");
    assert!((0.0..1.0).contains(&a));
    assert!((0.0..1.0).contains(&c));
    assert_ne!(a, c, "the stream must advance between evaluations");

    let integer = Expression::parse("randint(10)").unwrap();
    let mut context = EvalContext::with_seed(7);
    for _ in 0..64 {
        let value = integer.eval(&mut context).unwrap().as_number().unwrap();
        assert!((0.0..10.0).contains(&value));
        assert_eq!(value.fract(), 0.0);
    }
    assert_eq!(number("randint(0)"), 0.0);
}

#[test]
fn accepts_comments() {
    assert_eq!(number("1 // leading comment\n + 2"), 3.0);
    assert_eq!(number("1 /* inline */ + 2"), 3.0);
}

#[test]
fn parses_each_expression_once_and_reuses_it() {
    let expression = Expression::parse("x * 2").unwrap();
    assert_eq!(expression.source(), "x * 2");
    let mut context = EvalContext::new();
    context.set_variable("x", 4.0);
    assert_eq!(expression.eval(&mut context).unwrap(), Value::Number(8.0));
    context.set_variable("x", 10.0);
    assert_eq!(expression.eval(&mut context).unwrap(), Value::Number(20.0));
}
