use std::fmt;

use crate::frontend::parser::ast::Type;

/// Signature of a function or method.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionSig {
    pub params: Vec<Type>,
    pub return_type: Type,
}

/// Internal type representation used during type checking.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprType {
    /// A concrete Zara type (with type aliases resolved).
    Known(Type),
    /// A freshly instantiated class via `new Class(...)`.
    /// Assignable to `Class` (value) or `Class *` / base / archetype pointers.
    NewInstance(String),
    /// Result of `dynamic_cast(...)`, compatible with any class or archetype pointer/value.
    Dynamic,
    /// An empty array literal `[]`, compatible with any `T[]` or `T[0]`.
    EmptyArray,
    /// A function or method value.
    Function(FunctionSig),
    /// Variadic built-in function (`write`, `writeln`).
    BuiltinVariadic,
    /// Error recovery sentinel to prevent cascading type errors.
    Unknown,
}

impl ExprType {
    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Self::Known(Type::Int | Type::Float))
    }

    pub fn is_bool(&self) -> bool {
        matches!(self, Self::Known(Type::Bool))
    }
}

pub fn format_type(ty: &Type) -> String {
    match ty {
        Type::Void => "void".to_string(),
        Type::Int => "int".to_string(),
        Type::Float => "float".to_string(),
        Type::String => "string".to_string(),
        Type::Bool => "bool".to_string(),
        Type::Named(name) => name.clone(),
        Type::Pointer(inner) => format!("{} *", format_type(inner)),
        Type::Array(inner, Some(size)) => format!("{}[{}]", format_type(inner), size),
        Type::Array(inner, None) => format!("{}[]", format_type(inner)),
    }
}

impl fmt::Display for ExprType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Known(ty) => write!(f, "{}", format_type(ty)),
            Self::NewInstance(name) => write!(f, "{}", name),
            Self::Dynamic => write!(f, "dynamic_cast<?>"),
            Self::EmptyArray => write!(f, "[]"),
            Self::Function(sig) => {
                let params: Vec<String> = sig.params.iter().map(format_type).collect();
                write!(
                    f,
                    "fn({}) -> {}",
                    params.join(", "),
                    format_type(&sig.return_type)
                )
            }
            Self::BuiltinVariadic => write!(f, "builtin fn(...)"),
            Self::Unknown => write!(f, "<unknown>"),
        }
    }
}
