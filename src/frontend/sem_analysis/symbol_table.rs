use super::symbol::SymbolInfo;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use crate::frontend::sem_analysis::symbol::SymbolId;

#[derive(Debug, PartialEq, Clone)]
pub struct SymbolTable {
    symbols: HashMap<String, SymbolInfo>,
}

impl SymbolTable {
    //useful for creating new instances of Symbol table
    pub fn new() -> Self {
        Self {
            symbols: HashMap::new(),
        }
    }

    //add -> insert symbols in a symbol table
    pub fn add(&mut self, name: String, info: SymbolInfo) -> bool {
        match self.symbols.entry(name) {
            Entry::Vacant(entry) => {
                entry.insert(info);
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    ///update an existing symbol
    pub fn update(&mut self, name: &str, info: SymbolInfo) -> bool {
        if let Some(existing) = self.symbols.get_mut(name) {
            *existing = info;
            return true;
        }
        false
    }

    ///search for the symbol
    pub fn search(&self, name: &str) -> bool {
        self.symbols.contains_key(name)
    }

    ///retrieve information about the symbol
    pub fn retrieve(&self, name: &str) -> Option<&SymbolInfo> {
        self.symbols.get(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::parser::ast::Type;
    use crate::frontend::sem_analysis::symbol::{Symbol, Value};
    use utils::Location;

    fn create_symbol(id: u32, value: i64) -> SymbolInfo {
        SymbolInfo {
            id: SymbolId(id),
            kind: Symbol::Variable,
            data_type: Type::Int,
            value: Some(Value::Int(value)),
            position: Location { row: 1, col: 6 },
        }
    }
    //adding a new symbol
    #[test]
    fn test_add_symbol() {
        let mut table = SymbolTable::new();
        let info = create_symbol(2, 30);
        let result = table.add("age".to_string(), info);
        assert!(result);
        assert!(table.search("age"));
    }
    //. Test rejecting duplicate symbols
    #[test]
    fn test_reject_duplicate_symbol() {
        let mut table = SymbolTable::new();

        assert!(table.add("age".to_string(), create_symbol(1, 20)));

        assert!(!table.add("age".to_string(), create_symbol(2, 30)));

        let stored = table.retrieve("age").unwrap();

        assert!(matches!(stored.value.as_ref(), Some(Value::Int(20))));
    }

    // Test updating an existing symbol
    #[test]
    fn test_update_existing_symbol() {
        let mut table = SymbolTable::new();

        table.add("age".to_string(), create_symbol(1, 20));

        assert!(table.update("age", create_symbol(1, 25)));

        let stored = table.retrieve("age").unwrap();

        assert!(matches!(stored.value.as_ref(), Some(Value::Int(25))));
    }

    // Test updating a nonexistent symbol
    #[test]
    fn test_update_nonexistent_symbol() {
        let mut table = SymbolTable::new();

        assert!(!table.update("age", create_symbol(3, 25)));
    }

    // Test searching for an existing symbol
    #[test]
    fn test_search_existing_symbol() {
        let mut table = SymbolTable::new();

        table.add("age".to_string(), create_symbol(1, 20));

        assert!(table.search("age"));
    }

    // Test searching for a nonexistent symbol
    #[test]
    fn test_search_nonexistent_symbol() {
        let table = SymbolTable::new();

        assert!(!table.search("age"));
    }
    // Test retrieving an existing symbol
    #[test]
    fn test_retrieve_existing_symbol() {
        let mut table = SymbolTable::new();

        table.add("age".to_string(), create_symbol(1, 20));

        let stored = table.retrieve("age");

        assert!(stored.is_some());

        assert!(matches!(
            stored.unwrap().value.as_ref(),
            Some(Value::Int(20))
        ));
    }
    //retrieving symbol information -non existing
    #[test]
    fn test_retrieve_nonexistent_symbol() {
        let table = SymbolTable::new();

        assert!(table.retrieve("age").is_none());
    }
}
