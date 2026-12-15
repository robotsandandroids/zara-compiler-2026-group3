use crate::frontend::parser::ast::Type;
use utils::Location;

//Identify the type of symbol declared -> Symbol Category
#[derive(Debug, PartialEq, Clone)]
pub enum Symbol {
    Variable,
    Function,
    Class,
    Archetype,
    Impl,
    TypeAlias,
}

//store the value
#[derive(Debug, PartialEq, Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    String(String),
}

//associated value for the stored info
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolInfo {
    pub kind: Symbol,
    pub data_type: Type,
    pub value: Option<Value>,
    pub position: Location,
}
