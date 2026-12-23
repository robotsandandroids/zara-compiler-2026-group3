use crate::frontend::parser::ast::Type;
use utils::Location;

//unique symbol id --> every symbol registered has its own id
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct SymbolId(pub u32);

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
    pub id: SymbolId,
    pub kind: Symbol,
    pub data_type: Type,
    pub value: Option<Value>,
    pub position: Location,
}
