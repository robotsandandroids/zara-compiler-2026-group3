use super::symbol::SymbolInfo;
use super::symbol_table::SymbolTable;

//scope unique id
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScopeId(usize);

#[derive(Debug, PartialEq)]
pub struct Scope {
    symbols: SymbolTable,
    parent: Option<ScopeId>,
}
#[derive(Debug)]
pub struct ScopeArena {
    scopes: Vec<Scope>,
    current: ScopeId,
}

impl ScopeArena {
    //create Scope Arena - Global scope
    pub fn new() -> Self {
        let global_scope = Scope {
            symbols: SymbolTable::new(),
            parent: None,
        };

        ScopeArena {
            scopes: vec![global_scope],
            current: ScopeId(0),
        }
    }
    //current active scope
    pub fn current_scope(&self) -> ScopeId {
        self.current
    }
    pub fn current_scope_mut(&mut self) -> &mut Scope {
        &mut self.scopes[self.current.0]
    }
    //create a child and set it as the current scope
    pub fn enter_scope(&mut self) -> ScopeId {
        let new_scope = Scope {
            symbols: SymbolTable::new(),
            parent: Some(self.current),
        };

        let id = ScopeId(self.scopes.len());
        self.scopes.push(new_scope);
        self.current = id;
        
        id
    }
    //exit the  current scope -- return to the parent scope
    pub fn exit_scope(&mut self) -> bool {
        if let Some(parent) = self.scopes[self.current.0].parent {
            self.current = parent;
            true
        } else {
            false
        }
    }
    //declare symbols in the current scope and we return false if it already exists
    pub fn declare(&mut self, name: String, info: SymbolInfo) -> bool {
        self.scopes[self.current.0]
            .symbols
            .add(name, info)
    }
    //lexical scoping resolution
    pub fn lookup(&mut self, name: &str) -> Option<SymbolInfo> {
        let mut id = Some(self.current);
        while let  Some(scope_id) = id {
            let scope = &self.scopes[scope_id.0];

            if let Some(info) = scope.symbols.retrieve(name) {
                return Some(info.clone());
            }
            id = scope.parent;
        }
        None
    }
    //lookup the symbol only in the current scope
    pub fn lookup_current(&mut self, name: &str) -> Option<&SymbolInfo> {
        self.scopes[self.current.0]
            .symbols
            .retrieve(name)
    }

    //check whether a symbol exists in the current scope
    pub fn contains_current(&self, name: &str) -> bool {
        self.scopes[self.current.0]
            .symbols
            .search(name)
    }
}

impl Default for ScopeArena {
    fn default() -> Self {
        Self::new()
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::parser::ast::Type;
    use crate::frontend::sem_analysis::symbol::{Symbol, Value};
    use utils::Location;

    fn create_symbol(value: i64) -> SymbolInfo {
        SymbolInfo {
            kind: Symbol::Variable,
            data_type: Type::Int,
            value: Some(Value::Int(value)),
            position: Location { row: 1, col: 1 },
        }
    }

    #[test]
    fn creates_global_scope() {
        let arena = ScopeArena::new();

        assert_eq!(arena.current_scope(), ScopeId(0));
    }

    #[test]
    fn enters_and_exits_scope() {
        let mut arena = ScopeArena::new();

        let global = arena.current_scope();
        let child = arena.enter_scope();

        assert_ne!(global, child);
        assert_eq!(arena.current_scope(), child);

        assert!(arena.exit_scope());
        assert_eq!(arena.current_scope(), global);
    }

    #[test]
    fn rejects_duplicate_declarations_in_same_scope() {
        let mut arena = ScopeArena::new();

        assert!(arena.declare("age".to_string(), create_symbol(20)));

        assert!(!arena.declare("age".to_string(), create_symbol(30)));
    }

    #[test]
    fn child_scope_can_access_parent_symbols() {
        let mut arena = ScopeArena::new();

        arena.declare("age".to_string(), create_symbol(20));

        arena.enter_scope();

        let symbol = arena.lookup("age").unwrap();

        assert!(matches!(
            symbol.value.as_ref(),
            Some(Value::Int(20))
        ));
    }

    #[test]
    fn parent_scope_cannot_access_child_symbols() {
        let mut arena = ScopeArena::new();

        arena.enter_scope();

        arena.declare("score".to_string(), create_symbol(100));

        arena.exit_scope();

        assert!(arena.lookup("score").is_none());
    }

    #[test]
    fn allows_shadowing_in_nested_scopes() {
        let mut arena = ScopeArena::new();

        arena.declare("age".to_string(), create_symbol(20));

        arena.enter_scope();

        arena.declare("age".to_string(), create_symbol(30));

        let inner = arena.lookup("age").unwrap();

        assert!(matches!(
            inner.value.as_ref(),
            Some(Value::Int(30))
        ));

        arena.exit_scope();

        let outer = arena.lookup("age").unwrap();

        assert!(matches!(
            outer.value.as_ref(),
            Some(Value::Int(20))
        ));
    }

    #[test]
    fn lookup_current_does_not_search_parent() {
        let mut arena = ScopeArena::new();

        arena.declare("age".to_string(), create_symbol(20));

        arena.enter_scope();

        assert!(arena.lookup_current("age").is_none());
        assert!(arena.lookup("age").is_some());
    }

    #[test]
    fn cannot_exit_global_scope() {
        let mut arena = ScopeArena::new();

        assert!(!arena.exit_scope());

        assert_eq!(arena.current_scope(), ScopeId(0));
    }
}

